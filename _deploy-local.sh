#!/usr/bin/env bash
# 只在本地链部署 fair_core（带 local-fast-vest 的那一版）
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
cd /mnt/d/fair/program || exit 1
solana -u http://127.0.0.1:8899 program deploy target/deploy-local/fair_core.so \
  --program-id /mnt/d/fair/keys/program/fair-core-v6.json \
  -k /mnt/d/flpwe3/flp-curve-lab/keys/admin.json 2>&1 | tail -6
echo '--- program account ---'
solana -u http://127.0.0.1:8899 account fairMPLfy3SzF2zXoM326YFg4K4dku3b79Nq44JJd7f | head -6
