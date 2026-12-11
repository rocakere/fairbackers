# FAIR · fair-core v1（第六世界）源码镜像

本仓库只放**链上跑的那份程序源码**，用于 `solana-verify` 可复现构建与第三方核对。

| 项 | 值 |
|---|---|
| Program ID | `fairMPLfy3SzF2zXoM326YFg4K4dku3b79Nq44JJd7f` |
| 网络 | devnet（主网上线后同一份源码、同一套构建命令） |
| Upgrade authority | `JAw2puwRMQ3z29sv7LnHn5x12SprJfVhCg6qQUeq4DHk`（未弃权） |
| 指令数 | 25 |
| 构建产物 | `fair_core.so`，707,080 B |
| 产物 sha256 | `6a3dc5f8a0a030ace3be3859db773828ffbaf9bd59e99ccd0594471fea9c6e11` |
| 可验证哈希 | `e27752db1455cba1b5cb229f1bb77dc29ec1277fca2e18a58034b5a9648c53d5`（链上 = 重建） |
| verify 记录 | commit `09e65386` · slot `531905917` · tx `3ndTMSb7HNCE3T9dCmMfvgADgJFrBzs6ejYqfe8BAsWcu91NB9dGMxwipPYaAV3pmawE88c2cbVFHVpw8eZdnBjE` |
| 工具链 | Solana/Agave **v4.4.1**（SBPF v3）+ Anchor **0.31.0** |
| 构建命令 | `solana-verify build --library-name fair_core --arch v3` |

## 复现

```bash
git clone https://github.com/rocakere/fairbackers
cd fairbackers
solana-verify build --library-name fair_core --arch v3 \
  -b solanafoundation/solana-verifiable-build:4.4.1
solana-verify get-executable-hash target/deploy/fair_core.so

# 与链上比对
solana-verify get-program-hash -u https://api.devnet.solana.com \
  fairMPLfy3SzF2zXoM326YFg4K4dku3b79Nq44JJd7f
```

必须锁 `--arch v3`：devnet（Agave ≥4.4）已禁止部署 SBPF v0 产物。

## 本轮加固（相对上一版字节码）

1. `bind_pool` 增加迁移目标池的来源证明：读 DAMM `Config.pool_creator_authority`（偏移 40），为 SystemProgram 默认地址时整笔拒绝（`DammConfigIsPublic`），第三方无法抢先建池。
2. `verify_damm_pool` 由 3 项校验扩到 4 项：owner / 长度 / Anchor 判别子 `[241,154,109,4,17,177,109,188]` / `layout_version`（偏移 696，须为 1）。
3. `add_liquidity_vault` 增加 `operator` 签名者，且必须等于 `config.ops`。
4. 报价地板 `damm_pool_min_out` 改为 128×128→256 位全程无溢出算术（`umul128`/`udiv256`/`mul_div`），溢出显式 `MathOverflow`，不再静默回退到边际价。
5. 白名单结构新增 DAMM 池布局版本与判别子字段，外部布局升级不会被"自动适配"。

## 经济口径（写死在代码里的常量）

- 发币费 **0.01 SOL**（`CREATE_FEE_LAMPORTS`），在 `create_child_token` 末尾由发币人转进 `config.ops_vault`；前面任何校验失败整笔原子回滚，不会出现「收了钱没发成币」。
- 曲线毕业阈值 **恰好 400 SOL / 总量 10 亿**，偏离直接 `CurveShapeMismatch`，不是建议值。
- 母币 65% 曲线 / 30% 迁移进池永久锁定 / 5% 预留；子币 70% 曲线 / 30% 迁移进池。
- 回购单笔上限 **5 SOL**（`BUYBACK_MAX_LAMPORTS`），只有 `config.ops`（回购执行人，admin 两步之外可即时轮换的 `set_ops`）能调。
- 加池档位 **恰好 5 SOL**（`AUTO_EXEC_MIN_LAMPORTS`），金库超档后任何人可调 `add_liquidity_vault`。

## 三个出口

`exit_mode` 在 `create_child_token` 一笔交易里写死（0 = 销毁 / 1 = 分红 / 2 = 外接程序），**没有 setter、没有事后绑定、没有失败回落**。第三出口在指令内做四条件校验（地址非 System、非 executable、owner 非本协议、账户存在）。

## 还能改什么

只有三处，且全部要 admin 签名：三个收款地址（`set_dividend_authority` / `set_ops_owner` / `set_ops`）、白名单登记与启停（`allow_curve` / `set_curve_active` / `allow_damm` / `set_damm_active`）、`set_paused`。admin 移交是两步的（`propose_admin` → `accept_admin`）。

不存在 `set_params`、`close`、`migrate`、`set_upgrade_authority`；经济常量（费率、阈值、锁仓比例、5% 预留、`dev_beneficiary`）没有 setter。

**唯一没有放弃的是升级权**：主网前不烧，用来兜底；这也是当前最大的单点信任，已写在官网 audit 页的已知限制里。

## 版本0 的死因（为什么这一版参数化）

v0 把外部协议地址与账户布局写死在字节码里，弃权后外部一变就整体停摆。v1 把曲线表与 DAMM 池的偏移、预期费率、CPI 判别子全部放进白名单记录（`AllowedCurve` / `AllowedDamm`，一条记录 = 一代布局 + 一张迁移配置），换外部协议的动作变成「建新 config → 新增一条记录 → 新币走新记录」，老记录照旧跑老币，字节码不动。
