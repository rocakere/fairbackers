#!/usr/bin/env bash
J=/mnt/d/flpwe3/flp-curve-lab/node_modules/@meteora-ag/dynamic-bonding-curve-sdk/dist/
grep -rl "initialize_virtual_pool_with_token2022" "$J" 2>/dev/null | head
echo "--- in index.js around first hit:"
L=$(grep -n "initialize_virtual_pool_with_token2022" "$J/index.js" | head -1 | cut -d: -f1)
echo "line=$L"
sed -n "$((L-5)),$((L+40))p" "$J/index.js"
