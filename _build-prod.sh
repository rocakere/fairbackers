#!/usr/bin/env bash
# 编生产版（不带 local-fast-vest）：先清 sbf 缓存，避免复用本地联调的产物。
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
cd /mnt/d/fair/program || exit 1
rm -rf target/sbf-solana-solana
cargo build-sbf --manifest-path programs/fair-core/Cargo.toml > /mnt/d/fair/program/_build-prod.log 2>&1
echo "build exit=$?"
ls -l target/deploy/fair_core.so
sha256sum target/deploy/fair_core.so target/deploy-local/fair_core.so
