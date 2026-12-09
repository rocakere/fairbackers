//! 全局常量。第六世界口径：除 WSOL_MINT 与自有金库/PDA 外，不出现任何外部地址字面量。

use anchor_lang::prelude::*;

// ---------- PDA 种子 ----------
pub const CONFIG_SEED: &[u8] = b"config";
pub const TOKEN_CONFIG_SEED: &[u8] = b"token_config";
pub const ALLOWED_CURVE_SEED: &[u8] = b"allowed_curve";
pub const ALLOWED_DAMM_SEED: &[u8] = b"allowed_damm";
pub const LAUNCH_RECEIPT_SEED: &[u8] = b"launch_receipt";
pub const DIVIDEND_ROUND_SEED: &[u8] = b"dividend_round";
pub const DIVIDEND_CLAIM_SEED: &[u8] = b"dividend_claim";

pub const BURN_VAULT_SEED: &[u8] = b"burn_vault";
pub const DIVIDEND_VAULT_SEED: &[u8] = b"dividend_vault";
pub const LIQ_VAULT_SEED: &[u8] = b"liq_vault";
pub const OPS_VAULT_SEED: &[u8] = b"ops_vault";
pub const DEV_VAULT_SEED: &[u8] = b"dev_vault";

// ---------- 唯一允许的薄荷字面量 ----------
pub const WSOL_MINT: Pubkey = pubkey!("So11111111111111111111111111111111111111112");

// ---------- 供应与预留 ----------
/// 母子币同口径：10 亿枚，6 位小数。
pub const TOKEN_TOTAL_SUPPLY: u64 = 1_000_000_000 * 1_000_000;
pub const TOKEN_DECIMALS: u8 = 6;

/// 母币开发者预留 5%（子币无预留）。
pub const DEV_RESERVE_BPS: u16 = 500;
/// 预留锁仓。生产口径（与白皮书 2.7 一致）：180 天悬崖，之后每 30 天释放总量的 10%，
/// 共 10 期、每期 5,000,000 枚，第 480 天（约 16 个月）释放完毕。
/// 这是阶梯释放，不是连续线性：第 210 天才可领第一期，第 209 天可领数量仍是 0。
///
/// 本地联调用 `cargo build-sbf --features local-fast-vest`，改成 60s 悬崖 + 每 60s 一期
/// （迁移后 1 分钟开始解锁、每分钟放 1/10，660 秒走完）。默认构建永远走生产值。
#[cfg(feature = "local-fast-vest")]
pub const DEV_CLIFF_SECS: i64 = 60;
#[cfg(feature = "local-fast-vest")]
pub const DEV_PERIOD_SECS: i64 = 60;
#[cfg(not(feature = "local-fast-vest"))]
pub const DEV_CLIFF_SECS: i64 = 180 * 86_400;
#[cfg(not(feature = "local-fast-vest"))]
pub const DEV_PERIOD_SECS: i64 = 30 * 86_400;
/// 释放期数：10 期 × 每期 10% = 100%。
pub const DEV_PERIODS: u64 = 10;

// ---------- 税率（写死，无 setter） ----------
/// 曲线阶段 1.5%
pub const FEE_BPS_CURVE: u16 = 150;
/// 迁移后 0.5%
pub const FEE_BPS_POST: u16 = 50;
/// DBC 的费率分母：配置表里 `cliff_fee_numerator` 以 1e9 记 100%。
/// `allow_curve` 落库时按它把表里的真值换算成 bps，和 `FEE_BPS_CURVE` 对。
pub const DBC_FEE_DENOMINATOR: u64 = 1_000_000_000;

// ---------- 分账比例（写死，无 setter） ----------
pub const BPS_DENOM: u64 = 10_000;

/// 母币 4/3/2/1：销毁 / 分红 / 加池 / 运营
pub const MOTHER_BURN_BPS: u16 = 4_000;
pub const MOTHER_DIVIDEND_BPS: u16 = 3_000;
pub const MOTHER_LIQ_BPS: u16 = 2_000;
pub const MOTHER_OPS_BPS: u16 = 1_000;

/// 子币 85/10/5：创作者 / 母币销毁 / 母币加池
pub const CHILD_CREATOR_BPS: u16 = 8_500;
pub const CHILD_BURN_BPS: u16 = 1_000;
pub const CHILD_LIQ_BPS: u16 = 500;

// ---------- 自动执行阈值 ----------
/// 销毁与加池：金库余额 > 5 SOL 才自动执行。
pub const AUTO_EXEC_MIN_LAMPORTS: u64 = 5 * 1_000_000_000;

// ---------- 分红轮 ----------
// 数值直接沿用版本0 的 `DIVIDEND_THRESHOLD_LAMPORTS` / `DIVIDEND_MAX_LAMPORTS`，不自造新口径。
/// 开一轮分红的最小额度：金库余额不到 20 SOL 不开轮（摊到几百个地址连租金都不够）。
pub const DIVIDEND_MIN_LAMPORTS: u64 = 20 * 1_000_000_000;
/// 单轮分红上限：一轮最多发 200 SOL，多余的留在金库留给下一轮。
pub const DIVIDEND_MAX_LAMPORTS: u64 = 200 * 1_000_000_000;

// ---------- 金库出钱的护栏 ----------
/// 回购/加池的滑点余量：链上按池子实时储备自算理论输出，再打这个折扣当地板，
/// 调用方传的 min_* 只能在这个地板之上加严，不能放宽。3% 覆盖池费与取整。
pub const MAX_SLIPPAGE_BPS: u64 = 300;
// 加池没有额外的单次上限常量：档位就是 AUTO_EXEC_MIN_LAMPORTS（5 SOL，2.5 买 FAIR + 2.5 配对）。

// ---------- 曲线账户形状的默认偏移 ----------
// 仅作为 `allow_curve` 落库时的缺省值：运行期一律读 AllowedCurve，这里改了也不影响已建的表。
// 两组偏移必须分清——2026-12-08 在 devnet 上按真实账户逐字节量过：
//   * 曲线池（VirtualPool）账户：pool_config 72 / creator 104 / base_mint 136 /
//     base_reserve 232 / quote_reserve 240
//   * 曲线配置（PoolConfig）账户：leftover_receiver 72 / migration_quote_threshold 264 /
//     total_token_supply 344
pub const DEFAULT_POOL_CONFIG_OFF: u16 = 72;
pub const DEFAULT_POOL_CREATOR_OFF: u16 = 104;
pub const DEFAULT_POOL_BASE_MINT_OFF: u16 = 136;
pub const DEFAULT_POOL_BASE_RESERVE_OFF: u16 = 232;
pub const DEFAULT_POOL_QUOTE_RESERVE_OFF: u16 = 240;

pub const DEFAULT_CFG_LEFTOVER_OFF: u16 = 72;
pub const DEFAULT_CFG_THRESHOLD_OFF: u16 = 264;
pub const DEFAULT_CFG_SUPPLY_OFF: u16 = 344;

pub const DEFAULT_POOL_SEED: [u8; 8] = *b"pool\0\0\0\0";
pub const DEFAULT_POOL_SEED_LEN: u8 = 4;

// ---------- 曲线与迁移（设计清单 13、14） ----------
// 母币：65% 走曲线，30% 进池，5% 预留；子币：70% 走曲线，30% 进池。
pub const MOTHER_CURVE_BPS: u16 = 6_500;
pub const MOTHER_POOL_BPS: u16 = 3_000;
pub const CHILD_CURVE_BPS: u16 = 7_000;
pub const CHILD_POOL_BPS: u16 = 3_000;
/// 曲线走不到的量：母币 5%（即那 5000 万），子币 0。
/// 注意这**不是**建池时的 reserve 扣减——建池那笔交易里 10 亿全部铸进 base vault，
/// base reserve 也等于全量；5% 只是曲线数学上卖不到，迁移后作为 leftover 由
/// 曲线程序的 `withdraw_leftover` 提进 dev_vault。这里只作口径记录，合约不据此算 reserve。
pub const MOTHER_LEFTOVER_BPS: u16 = 500;
pub const CHILD_LEFTOVER_BPS: u16 = 0;
/// 进池部分 100% 永久锁定，creator 侧不留可提取额度。
pub const MIGRATION_LOCK_BPS: u16 = 10_000;
/// 迁移门槛 400 SOL。
pub const MIGRATION_QUOTE_THRESHOLD: u64 = 400 * 1_000_000_000;

// ---------- 曲线程序（DBC）内部 PDA 种子与领取指令 ----------
// 这里只出现种子，不写任何地址字面量：程序地址一律来自白名单，PDA 运行期现场推导。
// 2026-12-08 在 devnet 验过：["pool_authority"] 正是 DBC 的池权限 PDA，
// ["token_vault", mint, pool] 正是池的两个金库。
pub const DBC_POOL_AUTHORITY_SEED: &[u8] = b"pool_authority";
/// DAMM v2 的池权限 PDA 也用同一个 seed 字面量（program 不同，地址不同）。
/// 迁移后的金库由它持有，池本身不持有。
pub const DAMM_POOL_AUTHORITY_SEED: &[u8] = b"pool_authority";
/// DAMM v2 的 position 账户是 `[b"position", nft_mint]` 的 PDA。
/// 2026-12-08 在本地链上按真实 position 反推验证过：PDA([position, nft]) == tc.position。
pub const DAMM_POSITION_SEED: &[u8] = b"position";
/// DAMM v2 的池地址是 `[b"pool", 迁移配置, token_a_mint, token_b_mint]` 的 PDA，
/// token_a / token_b 按字节序排（与 DBC 同构）。2026-12-08 在本地链上按真实池反推验证过。
pub const DAMM_POOL_SEED: &[u8] = b"pool";

// ---------- DAMM 池账户布局（cp-amm v2，2026-12-08 本地链逐字节实测） ----------
pub const DAMM_POOL_TOKEN_A_MINT_OFF: usize = 168;
pub const DAMM_POOL_TOKEN_B_MINT_OFF: usize = 200;
/// 池里登记的两个金库地址。`bind_pool` 拿传入的金库与它们逐一比对，
/// 防止有人拿同一池子的其它代币账户（比如自己造的同 mint 假账户）顶替。
pub const DAMM_POOL_TOKEN_A_VAULT_OFF: usize = 232;
pub const DAMM_POOL_TOKEN_B_VAULT_OFF: usize = 264;
/// 收费模式：1 = OnlyB（只收 WSOL 侧），迁移池恒为该值。
pub const DAMM_POOL_COLLECT_FEE_MODE_OFF: usize = 484;
pub const DAMM_POOL_CREATOR_OFF: usize = 648;
/// `collect_fee_mode` 的取值：OnlyB。
pub const DAMM_COLLECT_FEE_MODE_ONLY_B: u8 = 1;
/// position 账户里 `pool` 字段的偏移（判别子 8 字节之后第一个字段）。
pub const DAMM_POSITION_POOL_OFF: usize = 8;
/// position 账户里 `permanent_locked_liquidity`（u128）的偏移。
/// 迁移后由 DBC/DAMM 锁定的那部分必须真的大于 0，才叫「永久锁」——否则绑上去的
/// 只是个空仓，加池的 SOL 立刻能被 creator 提走。
pub const DAMM_POSITION_LOCKED_LIQ_OFF: usize = 184;
pub const DBC_EVENT_AUTHORITY_SEED: &[u8] = b"__event_authority";
pub const DBC_TOKEN_VAULT_SEED: &[u8] = b"token_vault";
/// `claim_creator_trading_fee(max_amount_a: u64, max_amount_b: u64)`
pub const DBC_CLAIM_CREATOR_TRADING_FEE_DISC: [u8; 8] = [82, 220, 250, 189, 3, 85, 107, 45];
/// WSOL ATA 的账户长度，用于把「租金往返」从净收入里剔掉。
pub const WSOL_ACCOUNT_LEN: usize = 165;

// ---------- 杂项 ----------
pub const MAX_EXIT_DATA_LEN: usize = 256;
pub const MAX_PROOF_LEN: usize = 24;
