use anchor_lang::prelude::*;

/// 全局单例。所有自有金库地址在此登记一次，其他指令只按地址比对。
#[account]
#[derive(InitSpace)]
pub struct Config {
    /// 管理权（主网为多签）。
    pub admin: Pubkey,
    /// 两步移交的候选。
    pub pending_admin: Pubkey,
    /// 母币 mint，由 create_mother_mint 写入一次。
    pub mother_mint: Pubkey,
    /// 5% 预留的最终归属地址，初始化后不可改。
    pub dev_beneficiary: Pubkey,
    /// 运营金库收款人（多签），可换。
    pub ops_owner: Pubkey,
    /// 分红签名权归属（冷钱包，后期换多签），可换。
    pub dividend_authority: Pubkey,

    pub burn_vault: Pubkey,
    pub dividend_vault: Pubkey,
    pub liq_vault: Pubkey,
    pub ops_vault: Pubkey,
    /// 5% 预留在链上的落点：仅作「所有者」，曲线程序把 leftover 提到它的 ATA。
    pub dev_vault: Pubkey,

    // 版本1 删掉了版本0 的 sol_buffer / buyback_buffer：两条腿在 v1 里已经不需要中间账户
    // （销毁走 burn_vault、各金库由 System 转账直接付出去），留着只是两个永不被读取的地址。

    /// 母币曲线迁移完成的时间，开发者释放的计时起点（bind_pool 时写入）。
    pub mother_created_at: i64,
    /// 5% 预留已释放的数量（代币最小单位）。
    pub dev_released: u64,
    /// 已上线的币数（含母币）。
    pub token_count: u64,
    /// 已开轮、尚未领走的分红额度（lamports）。开轮加、领取减、封轮把未领部分退回。
    /// 与版本0 同口径：金库里只有一份钱，没有这本账，多轮就能把同一笔余额重复承诺出去。
    pub dividend_outstanding: u64,
    pub paused: bool,
    pub bump: u8,
    /// 回购执行人（keeper 热钥）。只有它能调 `burn_buyback`：
    /// 回购是「按市价买母币销毁」，本身没有价值外流的口子，但**什么时候买、一次买多少**
    /// 如果对外可预测，就会被人在前面挂着卖单吃价差。改成单签执行后，外部看不到下一笔的时点。
    /// 追加在结构体末尾，不动既有字段的任何偏移。
    pub ops: Pubkey,
}

/// 子币 85% 的三个出口。发币时锁定，之后不可改。
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, PartialEq, Eq, InitSpace, Debug)]
pub enum ExitMode {
    /// 直接付给 creator。
    Creator,
    /// 公益回归母币加池：打进母币加池金库。
    MotherLiquidity,
    /// 外接程序自定义出口：85% 直接转给 creator 指定的那个程序账户。
    /// 沿用版本0 的 FeeRoute 口径——只转账、不 CPI 调用外部程序。
    External,
}

/// 每个币（母/子）一份。以 mint 派生。
#[account]
#[derive(InitSpace)]
pub struct TokenConfig {
    pub mint: Pubkey,
    pub creator: Pubkey,
    pub is_mother: bool,

    /// 链上元数据，前端直接读，不依赖任何外部元数据程序。
    pub name: [u8; 32],
    pub symbol: [u8; 10],
    pub uri: [u8; 200],

    pub exit_mode: ExitMode,
    /// External 模式下 85% 的落点：必须由某个程序持有（不能是普通钱包），创建时校验。
    /// 其余模式为 default。
    pub exit_program: Pubkey,
    /// 历史字段：早期设计想用它锁定「CPI 数据哈希」，改成直付后不再读取。
    /// 保留只为不动 ABI 与账户布局；链上校验不再要求它非零。
    pub exit_data_hash: [u8; 32],

    pub curve_pool: Pubkey,
    pub curve_config: Pubkey,

    pub pool: Pubkey,
    pub position: Pubkey,
    pub position_nft: Pubkey,

    pub init_at: i64,
    pub migrated: bool,
    pub bump: u8,
}

/// 曲线白名单：一个 (dbc_program, dbc_config) 一行，附带读取形状所需的偏移。
/// 偏移分两组：`pool_*` 从曲线池账户读，`cfg_*` 从曲线配置账户读；为 0 表示该表不做该项校验。
/// 换池换表只需新增一行（或停用旧行），合约字节码不动、升级权可永久放弃。
#[account]
#[derive(InitSpace)]
pub struct AllowedCurve {
    pub dbc_program: Pubkey,
    pub dbc_config: Pubkey,
    /// 池 PDA 的种子前缀，例如 "pool"。
    pub pool_seed: [u8; 8],
    pub pool_seed_len: u8,
    /// mint 对是否按降序排列（true = 第一个 mint 较大）。
    pub sort_desc: bool,

    /// 池子里登记的 config 地址，必须等于本行 dbc_config。
    pub pool_config_off: u16,
    /// 池子的 creator。
    pub pool_creator_off: u16,
    /// 池子的 base mint，必须就是本次注册的币。
    pub pool_base_mint_off: u16,
    /// 池子的 base reserve，必须等于 `supply - leftover`。
    pub pool_base_reserve_off: u16,
    /// 池子的 quote reserve，注册时作为首笔募资快照。
    pub pool_quote_reserve_off: u16,

    /// 配置表的 leftover 收款人，母币必须等于本程序的 dev_vault。
    pub cfg_leftover_off: u16,
    /// 配置表的迁移门槛，必须等于 400 SOL。
    pub cfg_threshold_off: u16,
    /// 配置表的总供应，必须等于 10 亿（含 6 位小数）。
    pub cfg_supply_off: u16,
    /// 配置表里起始费率的偏移（DBC 的 cliff fee numerator，1e9 记为 100%）。
    /// `allow_curve` 落库时按这个偏移读配置表的真实值，与合约常量比对；
    /// 不再是「把常量写进表、再拿常量和常量比」那种自我循环。
    pub cfg_fee_off: u16,

    // ----- 经济参数声明（落库时由程序写入合约常量，调用方无权自定） -----
    // 费率在这里留一份，是为了让「这张表对外声明的是什么费率」在链上可读。
    // 曲线/进池比例（65/30/5、70/30）与迁移锁仓比例不在这里登记：
    // DBC 的配置账户里根本没有 `swap_base_amount` 这个字段（SDK 建表时已折算进曲线参数），
    // 链上读不到、也就没法校验，写进来只会变成一条写错也没人发现的自我声明
    // （母表的行写着子币的 70%，就是现成的例子）。比例口径统一由建表脚本
    // `create-configs.mjs` 的离线断言保证，链上不重复记账。
    /// 曲线阶段费率（bps）
    pub fee_bps_curve: u16,
    /// 迁移后费率（bps）
    pub fee_bps_post: u16,

    pub active: bool,
    pub bump: u8,
}

/// DAMM 程序白名单。
///
/// 一条记录 = 一代「cp-amm 布局 + 迁移配置」。所有偏移、预期费率、CPI 判别子都在这里登记，
/// 代码里一个都不写死：外部程序换布局时，动作是「建新 config → 新增一条记录 → 新币走新记录」，
/// 老记录照旧跑老币，合约字节码不动、升级权可以永久放弃。
/// 这正是版本0 的死因：它把外部地址写死在代码里，合约弃权后外部一变就整体停摆。
#[account]
#[derive(InitSpace)]
pub struct AllowedDamm {
    pub program: Pubkey,
    /// 曲线毕业时迁进的那张 DAMM 配置。用它 + 本币/WSOL 派生迁移目标池，`bind_pool`
    /// 强比对，防止把币绑到别人自建的 DAMM 池上——那样自动加池的 SOL 会流进别人的池。
    pub migration_config: Pubkey,

    // ----- 池账户布局（登记时由 admin 填写，全部强制非零） -----
    pub pool_cliff_fee_off: u16,
    pub pool_token_a_mint_off: u16,
    pub pool_token_b_mint_off: u16,
    pub pool_token_a_vault_off: u16,
    pub pool_token_b_vault_off: u16,
    pub pool_collect_fee_mode_off: u16,
    pub pool_creator_off: u16,

    // ----- position 账户布局 -----
    pub position_pool_off: u16,
    pub position_locked_liq_off: u16,

    // ----- 经济口径 -----
    /// 这一代池子应有的费率分子（1e9 记 100%）。迁移建池时由我们自己的 DBC 表
    /// （`migratedPoolFee`）写进池，与 cp-amm 的 config 无关，所以校验点在池账户上。
    pub expected_pool_fee: u64,
    /// `collect_fee_mode` 这一代应取的字节值（迁移池恒为 OnlyB）。
    pub collect_fee_mode_only_b: u8,

    // ----- CPI 判别子（指令 ABI 部分；账户顺序仍由代码决定，属协议级升级） -----
    pub disc_swap: [u8; 8],
    pub disc_add_liquidity: [u8; 8],
    pub disc_permanent_lock: [u8; 8],
    pub disc_claim_fee: [u8; 8],

    pub active: bool,
    pub bump: u8,
}

/// External 出口的精确登记：一笔 External 子币的 85% 只允许付给 `destination` 这一枚账户。
///
/// 2026-12-13 复核 P0-01：此前只按「owner 是某个程序」放行，既没有登记表，也把
/// `remaining_accounts[0]` 同时要求等于、又不等于 `exit_program`，正常路径必失败。
/// 现在改成「治理登记 + 精确地址」：PDA 由 destination 派生，登记时必须现场核对该账户
/// 的 owner 就是 `owner_program`，且不是可执行程序 / 本协议自有账户 / 代币账户 /
/// 升级加载器账户。分红地址一旦换人，需要新登记一条，不存在改字段绕过的路径。
#[account]
#[derive(InitSpace)]
pub struct AllowedExit {
    /// 85% 的唯一收款地址（写入 TokenConfig.exit_program 的那一枚）。
    pub destination: Pubkey,
    /// destination 的 owner program（普通钱包就是 System program）。
    pub owner_program: Pubkey,
    pub active: bool,
    pub bump: u8,
}

/// 每次发射的凭据，防重复记账。
#[account]
#[derive(InitSpace)]
pub struct LaunchReceipt {
    pub mint: Pubkey,
    pub mother_mint: Pubkey,
    pub pool: Pubkey,
    pub creator: Pubkey,
    pub is_mother: bool,
    /// 曲线阶段累计募得的 lamports（读 quote reserve 快照）。
    pub raised_lamports: u64,
    pub at_slot: u64,
    pub at_time: i64,
    pub bump: u8,
}

/// 一轮分红。root 由链下按真实钱包快照生成。
#[account]
#[derive(InitSpace)]
pub struct DividendRound {
    pub id: u64,
    pub root: [u8; 32],
    pub total_lamports: u64,
    pub claimed_lamports: u64,
    pub snapshot_slot: u64,
    pub created_at: i64,
    pub closed: bool,
    pub bump: u8,
}

/// 单轮单地址的领取记录，领过即存在。
#[account]
#[derive(InitSpace)]
pub struct DividendClaim {
    pub round_id: u64,
    pub claimant: Pubkey,
    pub amount: u64,
    pub bump: u8,
}
