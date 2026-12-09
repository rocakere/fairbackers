#!/usr/bin/env bash
J=/mnt/d/flpwe3/flp-curve-lab/node_modules/@meteora-ag/dynamic-bonding-curve-sdk/dist/index.js
L=$(grep -n "initializeToken2022Pool(" "$J" | head -1 | cut -d: -f1)
echo "line=$L"
sed -n "${L},$((L+55))p" "$J"
