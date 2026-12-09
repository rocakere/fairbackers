# FAIR / FLP v1 — 可验证构建源码镜像

公平发射协议（FairLaunch Protocol）版本 1 合约的**去密钥源码镜像**，用于 solana-verify 的可复现构建比对。仓库内不含私钥、助记词、`.env` 或任何 RPC 凭据；运行所需密钥与端点一律由使用者自己通过环境变量提供。

## 对象

| 项 | 值 |
| --- | --- |
| 程序名 | `fair-core`（Anchor，25 条指令） |
| Devnet Program ID | `fairMPLfy3SzF2zXoM326YFg4K4dku3b79Nq44JJd7f` |
| ProgramData | `HJSj1sjnHrHvPTLoEZvDdNeB3p7gsoqusEHS1XS5XbpS` |
| 升级权（当前未弃权） | `JAw2puwRMQ3z29sv7LnHn5x12SprJfVhCg6qQUeq4DHk` |
| 部署字节码 | 688,720 B · sha256 `a2d25cb06369dc97636fc7935ba436503fc31a8fffc095c9913b3c9b74fec0f1` |
| IDL | sha256 `f8651c0eb23ab50307a5b1790070f5cd2514f7caa3b4978f2832348439ea89fe` |

## 构建

```bash
anchor build
shasum -a 256 target/deploy/fair_core.so
```

重出的哈希应与上表一致；不一致通常是工具链版本不同，按 `Anchor.toml` / `rust-toolchain.toml` 固定版本后重试。

## 公开口径

经济参数（母币 40/30/20/10、子币 85/10/5、母币曲线 65/30/5、子币曲线 70/30/0、1.5% / 0.5% 费率、400 SOL 迁移门、5% 预留 180 天 cliff + 10×30 天、0.01 SOL 发币费、加池恰好 5 SOL、回购 5 SOL 上限、分红 20–200 SOL）全部是编译期常量。

链上可变面只有 6 条 admin-only setter（`set_ops_owner` / `set_dividend_authority` / `set_ops` / `set_paused` / `set_curve_active` / `set_damm_active`）与 `propose_admin` + `accept_admin` 两步移交。升级权当前保留在部署钥，主网计划移交 2/3 多签，弃权是之后单独一步。
