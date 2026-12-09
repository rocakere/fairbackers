#!/usr/bin/env bash
# 扫描所有本地密钥文件的地址与 devnet 余额，找出「还有一点 SOL」的钱包。
set -u
RPC=${RPC:-https://api.devnet.solana.com}

scan() {
  local f="$1"
  local pub
  pub=$(solana address -k "$f" 2>/dev/null) || return 0
  local bal
  bal=$(solana balance "$pub" --url "$RPC" 2>/dev/null | awk '{print $1}')
  echo "$(printf '%-52s' "$f") $pub  ${bal:-??}"
}

echo "=== D:/fair/keys ==="
for f in /mnt/d/fair/keys/*.json /mnt/d/fair/keys/*/*.json; do
  [ -f "$f" ] && scan "$f"
done

echo "=== ~/.fair-keys-v1-local ==="
for f in "$HOME"/.fair-keys-v1-local/*.json; do
  [ -f "$f" ] && scan "$f"
done

echo "=== D:/flpwe3 (admin / 旧版密钥) ==="
for f in /mnt/d/flpwe3/flp-curve-lab/keys/*.json /mnt/d/flpwe3/flp-treasury/keys/*.json; do
  [ -f "$f" ] && scan "$f"
done
