#!/usr/bin/env bash
RPC_SRC=${RPC_SRC:-https://devnet.helius-rpc.com/?api-key=${HELIUS_API_KEY}}
echo "helius:"
curl -s -m 12 -X POST "$RPC_SRC" -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"getHealth"}' | head -c 200
echo
echo "public:"
curl -s -m 12 -X POST https://api.devnet.solana.com -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"getHealth"}' | head -c 200
echo
echo "local:"
curl -s -m 5 -X POST http://127.0.0.1:8899 -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"getHealth"}' | head -c 200
echo
