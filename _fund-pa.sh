#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
solana -u http://127.0.0.1:8899 balance FhVo3mqL8PW5pH5U2CN4XE33DokiyZnUwuGpH2hmHLuM
solana -u http://127.0.0.1:8899 transfer FhVo3mqL8PW5pH5U2CN4XE33DokiyZnUwuGpH2hmHLuM 1 --allow-unfunded-recipient -k /mnt/d/flpwe3/flp-curve-lab/keys/admin.json 2>&1 | tail -3
solana -u http://127.0.0.1:8899 balance FhVo3mqL8PW5pH5U2CN4XE33DokiyZnUwuGpH2hmHLuM
