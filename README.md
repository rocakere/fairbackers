# FAIR · fair-core v1 — on-chain program source

This repository contains the program source that runs on-chain, published for `solana-verify` reproducible builds and
third-party review. Nothing else lives here: no front end, no scripts, no internal notes.

## Program facts

| Item | Value |
| --- | --- |
| Program ID | `fairMPLfy3SzF2zXoM326YFg4K4dku3b79Nq44JJd7f` |
| Networks | `mainnet-beta` and `devnet` share this address; this repository is the source for both deployments |
| Upgrade authority | mainnet `9G94KPpvS297Fk9DgH8oi1aif2hbBkdEqutWiV6HnoCb` (cold wallet 1) · devnet `JAw2puwRMQ3z29sv7LnHn5x12SprJfVhCg6qQUeq4DHk` — neither revoked |
| Instruction count | 25 |
| Artifact | `fair_core.so`, 739,280 B |
| Artifact sha256 | `55f4ac5f997d4b49f9543af62a030f2de4f8213241858d907b0aadef43e9c284` |
| On-chain match | ProgramData `HJSj1sjnHrHvPTLoEZvDdNeB3p7gsoqusEHS1XS5XbpS` holds an ELF with exactly this sha256 on both clusters (read over RPC on 2026-12-25); mainnet deploy slot `482633638`, devnet deploy slot `532738860` |
| Verification | Solscan's mainnet program page reports `Program is verified` (2026-12-25). An earlier devnet verify record from commit `09e65386` (slot `531905917`) predates both current deployments and is historical only. |
| Toolchain | Solana/Agave **v4.4.1** (SBPF v3) + Anchor **0.31.0** |
| Build command | `solana-verify build --library-name fair_core --arch v3` |

## Reproduce the build

```bash
git clone https://github.com/rocakere/fairbackers
cd fairbackers
solana-verify build --library-name fair_core --arch v3 \
  -b solanafoundation/solana-verifiable-build:4.4.1
solana-verify get-executable-hash target/deploy/fair_core.so

# compare against the program on chain
solana-verify get-program-hash -u https://api.mainnet-beta.solana.com \
  fairMPLfy3SzF2zXoM326YFg4K4dku3b79Nq44JJd7f
```

`--arch v3` is mandatory: devnet (Agave 4.4 and later) no longer accepts SBPF v0 artifacts.

## Hardening in this build (relative to the previous bytecode)

1. `bind_pool` proves the origin of the migration target pool: it reads DAMM `Config.pool_creator_authority` (offset 40)
   and rejects the whole transaction when that value is the System Program default address
   (`DammConfigIsPublic`), so a third party cannot front-run pool creation.
2. `verify_damm_pool` now checks four conditions instead of three: owner / account length / Anchor discriminator
   `[241,154,109,4,17,177,109,188]` / `layout_version` (offset 696, must equal 1).
3. `add_liquidity_vault` requires an `operator` signer that must equal `config.ops`.
4. The quote floor `damm_pool_min_out` is computed with full 256-bit arithmetic and no overflow
   (`umul128` / `udiv256` / `mul_div`); overflow raises `MathOverflow` instead of silently falling back to the
   marginal price.
5. The whitelist record carries the DAMM pool layout version and discriminator, so an external layout upgrade is never
   silently adopted.

## Economic parameters hard-coded in the program

- Launch fee **0.01 SOL** (`CREATE_FEE_LAMPORTS`), transferred from the creator into `config.ops_vault` at the end of
  `create_child_token`; any earlier check failing reverts the whole transaction, so a creator is never charged for a
  mint that did not happen.
- Curve graduation threshold is **exactly 400 SOL on a total supply of 1,000,000,000**; any deviation fails with
  `CurveShapeMismatch`. It is a checked invariant, not a recommendation.
- Mother token: 65% curve / 30% migrated into permanently locked liquidity / 5% reserved. Child token: 70% curve /
  30% migrated.
- Buyback is capped at **5 SOL per call** (`BUYBACK_MAX_LAMPORTS`) and can only be triggered by `config.ops`, a role
  that `set_ops` can rotate immediately, outside the two-step admin flow.
- Automatic liquidity tranche is **exactly 5 SOL** (`AUTO_EXEC_MIN_LAMPORTS`); once the vault holds more than that,
  anyone may call `add_liquidity_vault`.

## Three exit modes

`exit_mode` is written during `create_child_token` (0 = burn, 1 = dividends, 2 = external program). There is no
setter, no late binding and no fallback. The third exit validates four conditions inside the instruction: the address
is not the System Program, is not executable, is not owned by this protocol, and the account exists.

## What can still change

Only three things, all requiring an admin signature: the three payout addresses
(`set_dividend_authority` / `set_ops_owner` / `set_ops`), whitelist registration and activation
(`allow_curve` / `set_curve_active` / `allow_damm` / `set_damm_active`), and `set_paused`. Admin transfer is two-step
(`propose_admin` → `accept_admin`).

There is no `set_params`, `close`, `migrate` or `set_upgrade_authority`, and no setter for any economic constant
(fees, thresholds, lock ratios, the 5% reserve, `dev_beneficiary`).

**The upgrade authority is deliberately not burned yet.** It is retained as a safety net until mainnet is stable, and
it is the single largest trust assumption in the current design. This is disclosed on the audit page of the website.

## Why v0 was abandoned

v0 hard-coded external protocol addresses and account layouts into the bytecode, so once the authority was revoked any
external change would have halted the whole protocol. v1 moves the curve table, DAMM pool offsets, expected fees and
CPI discriminators into whitelist records (`AllowedCurve` / `AllowedDamm`; one record = one layout generation plus one
migration configuration). Adapting to an external protocol becomes "create a new config → add a record → new tokens use
the new record", while old records keep serving old tokens with unchanged bytecode.

---

## 中文说明

本仓库只放**链上实际运行的那份程序源码**，用于 `solana-verify` 可复现构建与第三方核对；不放前端、脚本或内部笔记。

| 项 | 值 |
| --- | --- |
| Program ID | `fairMPLfy3SzF2zXoM326YFg4K4dku3b79Nq44JJd7f` |
| 网络 | `mainnet-beta` 与 `devnet` 同一地址；本仓库是这两个部署的源码 |
| 升级权限 | 主网 `9G94KPpvS297Fk9DgH8oi1aif2hbBkdEqutWiV6HnoCb`（冷钱包1）· devnet `JAw2puwRMQ3z29sv7LnHn5x12SprJfVhCg6qQUeq4DHk`，均未弃权 |
| 指令数 | 25 |
| 构建产物 | `fair_core.so`，739,280 B |
| 产物 sha256 | `55f4ac5f997d4b49f9543af62a030f2de4f8213241858d907b0aadef43e9c284` |
| 链上核对 | ProgramData `HJSj1sjnHrHvPTLoEZvDdNeB3p7gsoqusEHS1XS5XbpS` 内的 ELF 在两条链上的 sha256 与上表完全一致（2026-12-25 经 RPC 读取）；主网部署 slot `482633638`、devnet slot `532738860` |
| 验证状态 | Solscan 主网程序页显示 `Program is verified`（2026-12-25）；早前 devnet 的 verify 记录（commit `09e65386`、slot `531905917`）早于当前两次部署，仅作历史 |
| 工具链 | Solana/Agave **v4.4.1**（SBPF v3）+ Anchor **0.31.0** |
| 构建命令 | `solana-verify build --library-name fair_core --arch v3` |

必须锁 `--arch v3`：devnet（Agave ≥ 4.4）已禁止部署 SBPF v0 产物。

**本轮加固**：`bind_pool` 校验迁移池来源（`DammConfigIsPublic`）；`verify_damm_pool` 由三项扩到四项（owner / 长度 /
判别子 / `layout_version`）；`add_liquidity_vault` 增加 `operator` 且须等于 `config.ops`；报价地板改 256 位无溢出算术；
白名单记录带池布局版本与判别子。

**经济常量写死在代码里**：发币费 0.01 SOL；曲线毕业阈值恰好 400 SOL / 10 亿总量，偏离即 `CurveShapeMismatch`；母币
65/30/5、子币 70/30/0；回购单笔上限 5 SOL，仅 `config.ops` 可调；加池档位恰好 5 SOL。

**三个出口**：`exit_mode` 在建币那一笔写死（0 销毁 / 1 分红 / 2 外接），无 setter、无事后绑定、无失败回落。

**还能改什么**：只有收款地址、白名单登记与启停、`set_paused`，且全部要 admin 签名；admin 移交为两步。不存在
`set_params` / `close` / `migrate` / `set_upgrade_authority`，经济常量没有 setter。

**唯一没有放弃的是升级权**：主网前不烧，用于兜底，这也是当前最大的单点信任，已写在官网 audit 页的已知限制里。