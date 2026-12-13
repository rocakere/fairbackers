use anchor_lang::prelude::*;
use anchor_spl::token_interface::{Mint, TokenInterface};

use crate::constants::*;
use crate::errors::FairError;
use crate::state::{AllowedCurve, AllowedDamm, Config, TokenConfig};
use crate::utils::{pubkey_at, u128_at, u64_at, verify_damm_config_guarded, verify_damm_pool};

/// 曲线池形状校验：注册与迁移两处共用同一套判定，避免「注册时按一种算法、运行时按另一种」。
/// 偏移全部来自白名单那一行，且 `allow_curve` 已强制每一项非零 —— 没有「这一项不校验」的开关。
/// 母币与子币目前同一口径（建池时池内都是 10 亿），`_is_mother` 保留给将来按母子分叉。
pub fn verify_curve_pool(
    a: &AllowedCurve,
    dbc_config_key: &Pubkey,
    cfg_data: &[u8],
    pool_key: &Pubkey,
    pool_data: &[u8],
    mint: &Pubkey,
    _is_mother: bool,
) -> Result<()> {
    // 经济参数不在这里复比。这一行由 `allow_curve` 建出来的那一刻已经把常量写进表、
    // 并当场读目标配置表的真实费率对过；而 AllowedCurve 的 PDA 只有本程序能写，
    // 运行期再拿常量跟常量比一次，只是自我循环。

    // 1. 池子必须挂在这张表下，而不是随便挂在别的 config 上。
    require_keys_eq!(
        pubkey_at(pool_data, a.pool_config_off as usize)?,
        *dbc_config_key,
        FairError::DbcConfigMismatch
    );

    // 2. 池子的 base mint 必须就是这枚币。
    require!(a.pool_base_mint_off >= 8, FairError::InvalidParameter);
    require_keys_eq!(
        pubkey_at(pool_data, a.pool_base_mint_off as usize)?,
        *mint,
        FairError::CurveShapeMismatch
    );

    // 3. 池子地址必须由 (seed, config, 两个 mint 按序) 派生——地址自己会说话。
    //    DBC 建池不排序，链上恒为 [seed, config, baseMint, WSOL]；但白名单里的 sort_desc
    //    是"表"级字段，而 base mint 每个币都不同，所以两种顺序都试，命中任一即通过。
    //    sort_desc 保留只为 ABI 兼容，不再决定成败。
    let wsol = WSOL_MINT;
    let seed_prefix = &a.pool_seed[..a.pool_seed_len as usize];
    let derive = |first: &Pubkey, second: &Pubkey| {
        Pubkey::find_program_address(
            &[
                seed_prefix,
                dbc_config_key.as_ref(),
                first.as_ref(),
                second.as_ref(),
            ],
            &a.dbc_program,
        )
        .0
    };
    let ordered = derive(mint, &wsol) == *pool_key || derive(&wsol, mint) == *pool_key;
    require!(ordered, FairError::CurveShapeMismatch);

    // 4. 表的口径：迁移门槛 400 SOL、总量 10 亿。两项都必校验（偏移已强制非零）。
    require_eq!(
        u64_at(cfg_data, a.cfg_threshold_off as usize)?,
        MIGRATION_QUOTE_THRESHOLD,
        FairError::CurveShapeMismatch
    );
    require_eq!(
        u64_at(cfg_data, a.cfg_supply_off as usize)?,
        TOKEN_TOTAL_SUPPLY,
        FairError::CurveShapeMismatch
    );

    // 5. 建池那一刻，池子手里必须是整整 10 亿。
    //    曲线程序把表里的 preMigrationTokenSupply（1e15）一次性铸进 base vault，并全额计入
    //    base_reserve；5%（母币）此刻也躺在里面，只是曲线数学上走不到它（曲线只卖 6.5 亿）。
    //    到迁移才分家：3 亿进 DAMM 永久锁，5000 万留作 leftover 由 withdraw_leftover 提走。
    //    这里只校验上界（`> 0 && <= 总量`）：池地址本身已是 PDA 派生的硬锚（上面第 3 步），
    //    严格相等反而会制造一个致命窗口 —— 建池、转 creator、注册是三笔交易，
    //    中间被任何人插一笔买入，这个池子就永远注册不了、发射彻底卡死。
    {
        let base_reserve = u64_at(pool_data, a.pool_base_reserve_off as usize)?;
        require!(
            base_reserve > 0 && base_reserve <= TOKEN_TOTAL_SUPPLY,
            FairError::CurveShapeMismatch
        );
        // 不对「池子已经卖过多少」设门槛：注册与建池是两笔交易，任何门槛都会让
        // 「晚一步注册」的币直接作废，而抢跑本来也拦不住（池子公开可买）。
        // 地址锚 + 形状校验已足够证明「这就是 DBC 从这张表为本币建的那个池」。
    }

    Ok(())
}

/// 从 SPL / Token-2022 账户原始数据里读 (mint, 持币人)。
/// 布局：0..32 mint、32..64 owner、64..72 amount。
fn token_account_mint_holder(acc: &UncheckedAccount) -> Result<(Pubkey, Pubkey)> {
    let data = acc.try_borrow_data()?;
    require!(data.len() >= WSOL_ACCOUNT_LEN, FairError::CurveShapeMismatch);
    let mut mint = [0u8; 32];
    mint.copy_from_slice(&data[0..32]);
    let mut holder = [0u8; 32];
    holder.copy_from_slice(&data[32..64]);
    Ok((Pubkey::new_from_array(mint), Pubkey::new_from_array(holder)))
}

/// 迁移完成后绑定 DAMM 池与永久锁定的 position，并给母币的释放时钟起跑。
#[derive(Accounts)]
pub struct BindPool<'info> {
    #[account(mut, seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [TOKEN_CONFIG_SEED, mint.key().as_ref()],
        bump = token_config.bump,
        constraint = token_config.mint == mint.key() @ FairError::InvalidParameter,
        constraint = token_config.pool == Pubkey::default() @ FairError::PoolAlreadyBound,
        constraint = token_config.curve_pool != Pubkey::default() @ FairError::LaunchNotRecorded
    )]
    pub token_config: Account<'info, TokenConfig>,

    #[account(address = token_config.mint @ FairError::InvalidParameter)]
    pub mint: InterfaceAccount<'info, Mint>,

    #[account(
        seeds = [ALLOWED_DAMM_SEED, damm_program.key().as_ref(), allowed_damm.migration_config.as_ref()],
        bump = allowed_damm.bump
    )]
    pub allowed_damm: Account<'info, AllowedDamm>,

    /// 首次绑池的执行人：必须是 `config.ops`。
    ///
    /// 绑池这一步本质上是「选仓」：`TokenConfig.pool` 一旦写入就被 `PoolAlreadyBound` 封死，
    /// 选错不可恢复，而 cp-amm 允许任何人在同一个池上开自己的 position。
    /// 2026-12-13 本地实测：攻击者自建仓 → 永久锁定 1 份流动性 → 调 bind_pool，
    /// 协议把攻击者的仓记成了自己的迁移仓。所以这一步不能由任何人触发。
    ///
    /// 注意：这不是「链上证明该仓由本次迁移创建」。真正的证明需要迁移指令内省，
    /// 超出单补丁范围；本轮用「ops 授权的首次绑定」收敛，残余风险是 ops 私钥失陷。
    pub operator: Signer<'info>,

    /// CHECK: 外部 AMM 程序
    pub damm_program: UncheckedAccount<'info>,

    /// CHECK: 池
    pub pool: UncheckedAccount<'info>,

    /// CHECK: 永久锁定的 position
    pub position: UncheckedAccount<'info>,

    pub position_nft: InterfaceAccount<'info, Mint>,


    /// CHECK: 池金库 a。mint / 持币人由本程序手工解析，不依赖 Anchor 对 token 程序的推断。
    pub vault_a: UncheckedAccount<'info>,
    /// CHECK: 池金库 b（同上）
    pub vault_b: UncheckedAccount<'info>,

    pub token_a_program: Interface<'info, TokenInterface>,
    pub token_b_program: Interface<'info, TokenInterface>,
}

pub fn bind_pool(ctx: Context<BindPool>) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    // 选仓权限：必须是 config.ops。除 ops 之外的任何地址（含 admin）都不行 ——
    // admin 管升级与升级权，ops 管资金动作，两者不混。
    require_keys_eq!(
        ctx.accounts.operator.key(),
        ctx.accounts.config.ops,
        FairError::Unauthorized
    );
    let a = &ctx.accounts.allowed_damm;
    require!(a.active, FairError::DammNotAllowed);
    require_keys_eq!(
        ctx.accounts.damm_program.key(),
        a.program,
        FairError::DammNotAllowed
    );
    require!(ctx.accounts.damm_program.executable, FairError::DammNotAllowed);

    require!(
        ctx.accounts.pool.owner == &a.program,
        FairError::CurveOwnerMismatch
    );
    require!(
        ctx.accounts.position.owner == &a.program,
        FairError::CurveOwnerMismatch
    );

    // 池子的两侧必须正好是「本币 / WSOL」，且 vault 归属与 mint 对得上。
    // 这里手工解析 token 账户的 mint / 持币人：不依赖 Anchor 对「用哪个 token 程序」的推断
    // （DAMM 池一个 vault 是 Token-2022、一个是 SPL Token，靠 InterfaceAccount 校验会误判）。
    let mint_key = ctx.accounts.mint.key();
    let (mint_a, holder_a) = token_account_mint_holder(&ctx.accounts.vault_a)?;
    let (mint_b, holder_b) = token_account_mint_holder(&ctx.accounts.vault_b)?;
    // 只认一个朝向：vault_a 必须是本币、vault_b 必须是 WSOL（与下面池账户数据的断言同一口径）。
    require!(
        mint_a == mint_key && mint_b == WSOL_MINT,
        FairError::CurveShapeMismatch
    );
    // 金库的持有者分两种：
    //   DBC 曲线池 —— 金库由池账户本身持有；
    //   DAMM v2 池 —— 金库由该程序的 pool_authority PDA 持有（池不持有）。
    // 两者都必须是本币/WSOL 的那一对，且两个金库归属一致。
    let (damm_authority, _) =
        Pubkey::find_program_address(&[DAMM_POOL_AUTHORITY_SEED], &a.program);
    let pool_key = ctx.accounts.pool.key();
    let by_pool = holder_a == pool_key && holder_b == pool_key;
    let by_damm = holder_a == damm_authority && holder_b == damm_authority;
    require!(by_pool || by_damm, FairError::CurveShapeMismatch);
    // 账户本身必须归 token 程序所有。只读 data 前 72 字节而不校验 owner，
    // 一个自己造的账户（data 里填上本币 / WSOL）就能把前面的 mint 与 pair 检查全部骗过去。
    let token_like = |k: &Pubkey| *k == anchor_spl::token::ID || *k == anchor_spl::token_2022::ID;
    require!(
        token_like(ctx.accounts.vault_a.owner) && token_like(ctx.accounts.vault_b.owner),
        FairError::CurveShapeMismatch
    );

    // position NFT 必须是 0 位小数、总量 1，且这把 NFT 由池子持有才叫永久锁。
    require!(ctx.accounts.position_nft.decimals == 0, FairError::InvalidParameter);
    require!(
        ctx.accounts.position_nft.supply == 1,
        FairError::InvalidParameter
    );

    // ---- 加固一：position 由 NFT 唯一确定，且它内部写的池就是传入的池 ----
    // 只锚 PDA 还不够：cp-amm 允许任何人给任意池开 position 自收手续费，
    // 「这个仓是我们的」要靠 position 里记的 pool 字段来证明。
    let (expected_position, _) = Pubkey::find_program_address(
        &[DAMM_POSITION_SEED, ctx.accounts.position_nft.key().as_ref()],
        &a.program,
    );
    require_keys_eq!(
        ctx.accounts.position.key(),
        expected_position,
        FairError::InvalidPosition
    );
    {
        let data = ctx.accounts.position.try_borrow_data()?;
        require_keys_eq!(
            pubkey_at(&data, a.position_pool_off as usize)?,
            ctx.accounts.pool.key(),
            FairError::InvalidPosition
        );
        // 仓里那一笔永久锁定量必须真的 > 0。只认「池和 NFT 对得上」不够：
        // 一个空仓（permanent_locked_liquidity = 0）也能通过地址校验，绑上去之后
        // `add_liquidity_vault` 注进来的流动性立刻能被 creator 撤走，"永久锁"就成了一句空话。
        require!(
            u128_at(&data, a.position_locked_liq_off as usize)? > 0,
            FairError::InvalidPosition
        );
    }

    // ---- 加固二：这枚 NFT 必须在本协议自己的 PDA 名下 ----
    // DBC 迁移时把 position NFT 打给了「池 creator」，落点是它自己建的那个普通代币账户，
    // 不是 (creator, nft) 的 ATA —— 而那个账户的 authority 就是 PDA，链下没人签得动，
    // 所以「先转进 ATA、再绑」在客户端根本做不到（2026-12-09 本地实测：Transfer owner does not match）。
    // 改为核 data 三项：mint = position_nft、owner = 本币的期望 PDA、amount = 1，且账户归 token 程序。
    // 期望 owner 按母子分叉，和建池时 creator 归谁完全一致（fees.rs 里同一口径）：
    //   母币 —— 曲线池 creator 是 config PDA，NFT 落在 config 名下；
    //   子币 —— creator 是这个币自己的 token_config PDA（曲线费只认 creator 签名，
    //           全放 config 就把所有子币的钱混成一个池，转不出 85% 单币口径），NFT 落在 token_config 名下。
    // 两个落点都是本程序的 PDA、链下无人能签：NFT 一旦进去就再也拿不出来，谁把自己的仓绑上来，
    // 仓就归协议，他自己再也领不到那仓上的手续费 ——「加池的钱被 creator 提走」这条断掉。
    // 跨币串用也不行：子币只能认自己的 token_config，拿别的币的仓会被下面的 owner 比对拒掉。
    // remaining[0] = 这枚 NFT 的持币账户，remaining[1] = curve_pool。
    {
        let holder = ctx
            .remaining_accounts
            .first()
            .ok_or(FairError::InvalidPosition)?;
        let prog_id = *holder.owner;
        require!(token_like(&prog_id), FairError::InvalidPosition);
        let expected_owner = if ctx.accounts.token_config.is_mother {
            ctx.accounts.config.key()
        } else {
            ctx.accounts.token_config.key()
        };
        let nft_key = ctx.accounts.position_nft.key();
        let data = holder.try_borrow_data()?;
        require!(data.len() >= WSOL_ACCOUNT_LEN, FairError::InvalidPosition);
        require_keys_eq!(pubkey_at(&data, 0)?, nft_key, FairError::InvalidPosition);
        require_keys_eq!(pubkey_at(&data, 32)?, expected_owner, FairError::InvalidPosition);
        require_eq!(u64_at(&data, 64)?, 1, FairError::InvalidPosition);
    }

    // ---- 加固三：池必须是 DBC 从这条曲线迁移出来的那一个 ----
    // 只要求「owner 是 DAMM、vault 是本币/WSOL」是可以被绕的：任何人拿真币自建一个 DAMM 池，
    // 把币绑过去，之后 `add_liquidity_vault` 每轮 5 SOL 就自动注进别人的池。
    // 迁移目标由 [b"pool", 迁移配置, 本币, WSOL] 唯一确定。
    //
    // 注意：**不能用 pool.creator 当防抢先的证明**。cp-amm 的 initializePool 里 creator
    // 是非 signer 字段，调用方想填谁就填谁（第三轮复核 2026-12-10 指出，旧注释这里写错了）。
    // 真正的保证是这四条叠加：
    //   1) 池地址必须等于上面那个 PDA 派生值 —— 任何人无法在别的地址上造出「同名池」；
    //   2) position NFT 的 owner 必须是本币自己的保管人（config / token_config）；
    //   3) position 的 permanent_locked_liquidity 必须 > 0（空仓可被 creator 随时撤走）；
    //   4) 调用者必须是 config.ops（选仓权收口，2026-12-13 P0-2 修复）。
    // 第 3 条**不是**「等于池上登记的永久锁量」：池总永久锁量是各仓累加值，
    // 任何人在同一池上锁一笔粉尘就能让等式永久不成立，反而变成低成本拒绑。
    // 因此不引入池总锁量登记，也就不需要在 AllowedDamm 里加偏移。
    // 抢先初始化一个 **PDA 地址** 上的池是做不到的：那个地址只能由 cp-amm 自己签出来。
    {
        // DBC 程序地址不写死：curve_pool 的 owner 就是它（建币时已按白名单校验过），
        // 再由它现场推导 pool_authority。
        let curve_pool = ctx
            .remaining_accounts
            .get(1)
            .ok_or(FairError::CurveShapeMismatch)?;
        require_keys_eq!(
            curve_pool.key(),
            ctx.accounts.token_config.curve_pool,
            FairError::CurveShapeMismatch
        );
        let dbc_program = *curve_pool.owner;
        let (dbc_authority, _) =
            Pubkey::find_program_address(&[DBC_POOL_AUTHORITY_SEED], &dbc_program);

        // 池子的两个 mint 只认一个方向：token_a = 本币、token_b = WSOL。
        // 本地链上实测母池 7hApgAoogPVuPhUFGKdVU8yTYsMrnzMoTeH1Cyd84hrc 正是这个朝向，
        // 而 `burn_buyback` / `add_liquidity_vault` 的 swap 里 mint_a / mint_b 是写死的
        // （a = 本币、b = WSOL）。原来两种顺序都放行，等于给「能绑上、绑上之后三条指令全废」
        // 留了一条分支 —— 收紧成单向，坏分支从源头消失。
        let pool_key = ctx.accounts.pool.key();
        let pool_owner = *ctx.accounts.pool.owner;
        let data = ctx.accounts.pool.try_borrow_data()?;
        // 规则与 claim_pool_fee / burn_buyback / add_liquidity_vault 共用同一个函数：
        // 传进来的这条白名单记录是哪张 config，池就必须是那张 config 派生出来的；
        // 顺带校验 owner、判别子、长度、布局版本与迁移后的 0.5% 费率。
        verify_damm_pool(a, &pool_owner, &mint_key, &pool_key, &data)?;

        let token_a = pubkey_at(&data, a.pool_token_a_mint_off as usize)?;
        let token_b = pubkey_at(&data, a.pool_token_b_mint_off as usize)?;
        require!(
            token_a == mint_key && token_b == WSOL_MINT,
            FairError::CurveShapeMismatch
        );
        // 传入的两个金库必须是池里登记的那两个，不是「mint 对得上的任意代币账户」。
        // 后面 `claim_pool_fee` / `add_liquidity_vault` 都靠这两个地址做 CPI 目标，
        // 绑错一次，钱就会转进别人准备好的同名 mint 账户。
        require_keys_eq!(
            ctx.accounts.vault_a.key(),
            pubkey_at(&data, a.pool_token_a_vault_off as usize)?,
            FairError::VaultMismatch
        );
        require_keys_eq!(
            ctx.accounts.vault_b.key(),
            pubkey_at(&data, a.pool_token_b_vault_off as usize)?,
            FairError::VaultMismatch
        );
        require!(
            data.get(a.pool_collect_fee_mode_off as usize).copied() == Some(a.collect_fee_mode_only_b),
            FairError::CurveShapeMismatch
        );
        require_keys_eq!(
            pubkey_at(&data, a.pool_creator_off as usize)?,
            dbc_authority,
            FairError::CurveShapeMismatch
        );

        // ---- 加固四：迁移用的 cp-amm 配置必须是「白名单登记 ∩ 受控 ∩ 归 DBC」 ----
        // remaining[2] = cp-amm Config（池配置）。只要求「受控」（authority 非默认）
        // 挡不住第三方用自己的受控 config 抢建池；必须同时是 allow_damm 登记的那一张
        // （config.key 等值），且它的 pool_creator_authority 就是本池 DBC 程序的
        // pool_authority（现场 PDA 推导比对），才算「这池只能由 DBC 迁移产生」。
        let damm_config = ctx
            .remaining_accounts
            .get(2)
            .ok_or(FairError::CurveShapeMismatch)?;
        let cfg_owner = *damm_config.owner;
        let cfg_data = damm_config.try_borrow_data()?;
        verify_damm_config_guarded(
            &ctx.accounts.damm_program.key(),
            &a.migration_config,
            damm_config.key,
            &cfg_owner,
            &cfg_data,
            &dbc_program,
        )?;
    }


    let is_mother = ctx.accounts.token_config.is_mother;
    let tc = &mut ctx.accounts.token_config;
    tc.pool = ctx.accounts.pool.key();
    tc.position = ctx.accounts.position.key();
    tc.position_nft = ctx.accounts.position_nft.key();
    tc.migrated = true;

    // 母币 5% 的释放时钟从这一刻起跑：迁移完成，leftover 即将/已经提进 dev_vault。
    // 放在注册时起跑会让悬崖提前走完，等于把锁仓缩水。
    if is_mother {
        ctx.accounts.config.mother_created_at = Clock::get()?.unix_timestamp;
    }

    emit!(PoolBound {
        mint: mint_key,
        pool: tc.pool,
        position: tc.position,
        position_nft: tc.position_nft,
    });
    Ok(())
}

#[event]
pub struct PoolBound {
    pub mint: Pubkey,
    pub pool: Pubkey,
    pub position: Pubkey,
    pub position_nft: Pubkey,
}
