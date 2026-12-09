#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
cd /mnt/d/fair/program || exit 1
K=$HOME/.fair-keys-v1-local
for n in dev ops div; do
  [ -f "$K/$n.json" ] || solana-keygen new --no-bip39-passphrase -s -o "$K/$n.json" >/dev/null 2>&1
done
DEV=$(solana-keygen pubkey "$K/dev.json")
OPS=$(solana-keygen pubkey "$K/ops.json")
DIV=$(solana-keygen pubkey "$K/div.json")
echo "dev=$DEV ops=$OPS div=$DIV"

export RPC=http://127.0.0.1:8899
export PAYER_KEY=/mnt/d/flpwe3/flp-curve-lab/keys/admin.json
export FAIR_KEYS_DIR=$K
export DAMM_CONFIG=A8gMrEPJkacWkcb3DGwtJwTe16HktSEfvwtuDh2MCtck
export DBC_MOTHER_CONFIG=6dR9DxZBCVFcfhGtwJdQmZmnJfKTaR1XPqopMzvmU7j4
export MOTHER_NAME=FAIR
export MOTHER_SYMBOL=FAIR
export MOTHER_URI=https://fair.local/mother.json
export DEV_BENEFICIARY=$DEV
export OPS_OWNER=$OPS
export DIVIDEND_AUTHORITY=$DIV
export CONFIRM=1
node scripts/bootstrap-mother.mjs 2>&1 | tail -25
