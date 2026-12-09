#!/usr/bin/env bash
set -u
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:/usr/local/bin:/usr/bin:/bin"
cd /mnt/d/fair/program
anchor idl build -o target/idl/fair_core.json > /mnt/d/fair/program/_idlbuild.log 2>&1
echo "exit=$?" >> /mnt/d/fair/program/_idlbuild.log
