//! 全局常量。第六世界口径：除 WSOL_MINT 与自有金库/PDA 外，不出现任何外部地址字面量。

use anchor_lang::prelude::*;

// ---------- PDA 种子 ----------
pub const CONFIG_SEED: &[u8] = b"config";
pub const TOKEN_CONFIG_SEED: &[u8] = b"token_config";
pub const ALLOWED_CURVE_SEED: &[u8] = b"allowed_curve";
pub const ALLOWED_DAMM_SEED: &[u8] = b"allowed_damm";
/// External 出口登记的 PDA 前缀（由 destination 一枚账户派生）。
pub const ALLOWED_EXIT_SEED: &[u8] = b"allowed_exit";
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

/// 发币固定手续费：0.01 SOL，从发币人（payer）直接转进运营金库 `config.ops_vault`。
/// 写死成常量、不给 setter —— 一旦对外开放可变费率，冻结就没有意义。
/// 注意：只有走本程序 `create_child_token` 登记的发币才收得到；
/// 绕过平台直接去曲线程序建池的人本来就拿不到曲线费分成与迁移绑定，这是「平台费」的天然边界。
pub const CREATE_FEE_LAMPORTS: u64 = 10_000_000;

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
/// 加池「买一半」的滑点余量：链上按池子实时储备自算理论输出，再打这个折扣当地板，
/// 调用方传的 min_* 只能在这个地板之上加严，不能放宽。
///
/// 第六轮复核（2026-12-12）实测：`damm_pool_min_out` 的闭式解是**不含手续费**的单区间
/// 恒定乘积解，而 cp-amm 实际成交要扣基础费与动态费（本地迁移池实测合计 2.411%）。
/// 原值 300 bps 时，地板已经占到官方可成交量的 99.4%，只剩 0.6% 余量——费率或价格
/// 稍有变化，地板就会高过真实可成交量，回购与加池变成永久 revert。
///
/// 改 600 bps：地板 = 理论 × 94%，扣掉 2.411% 费差后仍有约 3.6% 的缓冲；最坏情况
/// （`config.ops` 热钥被控）价差从 3% 放宽到 6%，与回购侧 10% 的口径同一量级。
/// 正解是先把费率从理论值里扣掉再打滑点（需改指令参数），排进 v1.1，不塞进冻结窗口。
pub const MAX_SLIPPAGE_BPS: u64 = 600;

/// 回购单笔上限：一次最多从销毁金库拿 5 SOL 出去买母币销毁，够一轮就停。
/// 分批发的好处是即使池子深度一时变薄，也只会有一小笔买在高位，且不会把金库一次清空。
pub const BUYBACK_MAX_LAMPORTS: u64 = 5 * 1_000_000_000;

/// 回购的链上滑点地板（bps）。逻辑与加池买入侧同一套 `onchain_min_out`：
/// 按执行当时的池子储备现算理论输出，再打这个折扣；调用方给的 `min_fair_out` 只能更严。
/// 取 10%（加池买入侧是 3%）：回购没有前端、没有即时重报价，容差留宽一点，
/// 避免正常行情波动把销毁卡死；ops 热钥若在 10% 之外作恶，这一笔直接做不出去。
pub const BUYBACK_SLIPPAGE_BPS: u64 = 1_000;

/// 加池「配对预算至少真正用掉」的下限（bps）。低于这条线就是「只买不配」：
/// 调用方传 delta = 1，合约仍会先吃掉 2.5 SOL 的买盘，白皮书的
/// 「链上不存在买了还没加的中间态」也就不成立。
/// 取 90% 而不是 95%：keeper 按配对预算的 97% 报价，扣池费与取整后还有余量，
/// 3% 的报价容忍也要留出空间；90% 已足以拒掉 delta 极小这类调用。
pub const MIN_PAIR_USED_BPS: u64 = 9_000;

// ---------- cp-amm 迁移侧的写死参数（方案二） ----------
/// 迁移后池费率在 cp-amm 池账户里的记法：1e9 记 100%，所以 0.5% = 5,000,000。
/// 由 `FEE_BPS_POST` 直接推出来，两个常量不会再各写一个数。
pub const DAMM_POOL_FEE_NUMERATOR: u64 = FEE_BPS_POST as u64 * (DBC_FEE_DENOMINATOR / 10_000);
/// cp-amm v2 只收 b 侧费用的 collect_fee_mode 取值。
pub const DAMM_COLLECT_FEE_MODE_ONLY_B: u8 = 1;
/// 四条 CPI 的判别子写死在这里：`allow_damm` 登记时必须逐位等于常量，
/// 管理员不能再自选「调哪条指令」（账户顺序本来就写死，这样连指令也被钉住）。
/// 换 AMM 版本导致编号变化时，只能升级合约 —— 这一点写进 runbook 的触发条件。
pub const DAMM_DISC_SWAP: [u8; 8] = [248, 198, 158, 145, 225, 117, 135, 200];
pub const DAMM_DISC_ADD_LIQUIDITY: [u8; 8] = [181, 157, 89, 67, 143, 182, 52, 72];
pub const DAMM_DISC_PERMANENT_LOCK: [u8; 8] = [165, 176, 125, 6, 231, 171, 186, 213];
pub const DAMM_DISC_CLAIM_FEE: [u8; 8] = [180, 38, 154, 17, 133, 33, 162, 211];

// ---------- cp-amm 池账户里报价用的两个字段（写死，与白名单记录无关） ----------
// 这两个不是「布局参数」而是「报价输入」：它们决定地板算得对不对，
// 所以不能由 admin 登记，必须钉在字节码里。偏移量由 cp-amm 官方 IDL
// 的 Pool 结构逐字段累加得到（pool_fees 160 + 6 个 pubkey 192 + liquidity 16 …），
// 并与已经写进 AllowedDamm 的 mint/vault/collect_fee_mode/creator 偏移互相印证：
// 168 / 200 / 232 / 264 / 484 / 648 全部对得上。
pub const DAMM_POOL_LIQUIDITY_OFF: usize = 360;
pub const DAMM_POOL_SQRT_PRICE_OFF: usize = 456;
pub const DAMM_POOL_MIN_LEN: usize = 1112;
/// 支持的 cp-amm 池布局版本（偏移 696，u8）。外部升级抬高版本时必须先升级本程序，
/// 不能「自动适配」——固定偏移读取在布局变化后只会读到错位字段。
pub const DAMM_POOL_LAYOUT_VERSION_OFF: usize = 696;
pub const DAMM_POOL_LAYOUT_VERSION: u8 = 1;
/// account:Pool 的 Anchor 判别子。写死用于拒绝「同长度、同 owner 的别的账户」。
pub const DAMM_POOL_DISC: [u8; 8] = [241, 154, 109, 4, 17, 177, 109, 188];

/// cp-amm `Config`（池配置）账户里 `pool_creator_authority` 的偏移（含 8 字节判别子）。
/// 该字段非 SystemProgram 默认地址时，只有它能用这张 config 建新池；
/// `bind_pool` 用它把「迁移目标池只能由 DBC 创建」变成链上可验证条件。
pub const DAMM_CONFIG_CREATOR_AUTH_OFF: usize = 40;
/// cp-amm `Config` 当前版本账户长度（实测 devnet 上 328 字节）。
pub const DAMM_CONFIG_MIN_LEN: usize = 328;
/// cp-amm `Config` 的 Anchor 判别子（2026-12-11 在 devnet 上 A8gMrE…tck 实测）。
/// 只校验 owner + 长度是不够的：cp-amm 下任何 328 字节以上的账户都能冒充配置，
/// 只要第 40 字节起不是默认地址。判别子把「这是不是一张 Config」也钉死。
pub const DAMM_CONFIG_DISC: [u8; 8] = [155, 12, 170, 224, 30, 250, 204, 130];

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

// ---------- DAMM 池账户布局 ----------
// 这些偏移**不再写在代码里**：cp-amm 每一次布局变更，靠新增一条 `allowed_damm` 记录即可适配，
// 合约字节码不动、升级权可永久放弃。当前这一代（cp-amm v2，2026-12-08 本地链逐字节实测）的取值：
//   token_a_mint@168  token_b_mint@200  token_a_vault@232  token_b_vault@264
//   collect_fee_mode@484(1=OnlyB)  creator@648  cliff_fee@8(0.5% = 5_000_000 / 1e9)
//   position: pool@8  permanent_locked_liquidity@184
// 它们现在只出现在 `scripts/bootstrap-mother.mjs` 的登记参数里，链上以记录为准。

pub const DBC_EVENT_AUTHORITY_SEED: &[u8] = b"__event_authority";
pub const DBC_TOKEN_VAULT_SEED: &[u8] = b"token_vault";
/// `claim_creator_trading_fee(max_amount_a: u64, max_amount_b: u64)`
pub const DBC_CLAIM_CREATOR_TRADING_FEE_DISC: [u8; 8] = [82, 220, 250, 189, 3, 85, 107, 45];
/// WSOL ATA 的账户长度，用于把「租金往返」从净收入里剔掉。
pub const WSOL_ACCOUNT_LEN: usize = 165;

// ---------- 杂项 ----------
pub const MAX_EXIT_DATA_LEN: usize = 256;
pub const MAX_PROOF_LEN: usize = 24;
