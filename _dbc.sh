#!/usr/bin/env bash
J=/mnt/d/flpwe3/flp-curve-lab/node_modules/@meteora-ag/dynamic-bonding-curve-sdk/dist/index.js
echo "--- createPool occurrences:"
grep -n "createPool" "$J" | head -20
echo "--- discriminator table near createPool:"
grep -n "global:create_pool" "$J" | head -5
