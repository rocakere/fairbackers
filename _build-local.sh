#!/usr/bin/env bash
# 本地联调构建：带 local-fast-vest（dev 预留 60s 悬崖 + 600s 线性）。
# 产物单独放 target/deploy-local/，不覆盖生产用的 target/deploy/fair_core.so。
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
cd /mnt/d/fair/program || exit 1
cargo build-sbf --manifest-path programs/fair-core/Cargo.toml --features local-fast-vest 2>&1 | tail -8
mkdir -p target/deploy-local
cp target/deploy/fair_core.so target/deploy-local/fair_core.so
ls -l target/deploy-local/fair_core.so
