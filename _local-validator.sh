#!/usr/bin/env bash
# 本地链：克隆 DBC / DAMM v2 / Token-2022 / WSOL / DAMM 迁移表，只跑本地。
# 用法：bash _local-validator.sh [reset]
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
set -e
LEDGER=${LEDGER_DIR:-$HOME/fair-local-ledger}
LOG=$HOME/fair-local-ledger.log
RESET=""
[ "$1" = "reset" ] && RESET="--reset"
SRC="${RPC_SRC:-https://api.devnet.solana.com}"
echo "clone source: ${SRC%%\?*}"

pkill -f solana-test-validator 2>/dev/null || true
sleep 2
mkdir -p "$LEDGER"
nohup solana-test-validator $RESET \
  --ledger "$LEDGER" \
  --url "$SRC" \
  --rpc-port 8899 --faucet-port 9900 \
  --clone-upgradeable-program dbcij3LWUppWqq96dh6gJWwBifmcGfLSB5D4DuSMaqN \
  --clone-upgradeable-program cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG \
  --clone TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA \
  --clone TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb \
  --clone So11111111111111111111111111111111111111112 \
  --clone A8gMrEPJkacWkcb3DGwtJwTe16HktSEfvwtuDh2MCtck \
  > "$LOG" 2>&1 &
echo "pid=$!"
for i in $(seq 1 60); do
  if curl -s -m 3 -X POST http://127.0.0.1:8899 -H 'Content-Type: application/json' \
      -d '{"jsonrpc":"2.0","id":1,"method":"getHealth"}' | grep -q ok; then
    echo "validator up after ${i}s"; break
  fi
  sleep 2
done
tail -5 "$LOG"
