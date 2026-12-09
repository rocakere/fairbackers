#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
echo -n "slot(devnet via solana-cli): "
solana -u https://api.devnet.solana.com slot 2>&1 | head -3
echo -n "getAccountInfo dbcij3 via curl: "
curl -s -m 20 -X POST https://api.devnet.solana.com -H 'Content-Type: application/json' \
 -d '{"jsonrpc":"2.0","id":1,"method":"getAccountInfo","params":["dbcij3LWUppWqq96dh6gJWwBifmcGfLSB5D4DuSMaqN",{"encoding":"base64","dataSlice":{"offset":0,"length":0}}]}' | head -c 300
echo
echo "proxy env: HTTP_PROXY=$HTTP_PROXY HTTPS_PROXY=$HTTPS_PROXY ALL_PROXY=$ALL_PROXY"
