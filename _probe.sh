#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
echo "solana: $(solana --version)"
echo "validator: $(solana-test-validator --version 2>&1 | head -1)"
echo -n "devnet health: "
curl -s -m 15 -X POST https://api.devnet.solana.com -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"getHealth"}'
echo
echo -n "ports 8899/9900: "
(ss -ltn 2>/dev/null | grep -E ':8899|:9900') || echo "free"
df -h /mnt/d | tail -1
