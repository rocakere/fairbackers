use anchor_lang::prelude::*;

use crate::constants::*;
use crate::errors::FairError;
use crate::state::{AllowedCurve, AllowedDamm, AllowedExit, Config};
use crate::instructions::mint::{loader_owned, token_like_owner};
use crate::utils::verify_damm_config_guarded;

#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct AllowCurveArgs {
    pub pool_seed: [u8; 8],
    pub pool_seed_len: u8,
    /// 历史字段：早先用来在派生池地址时决定两个 mint 的先后。现已两种顺序都认，
    /// 保留下只为不破坏已有调用方的参数布局。
    pub sort_desc: bool,
    /// 池账户偏移
    pub pool_config_off: u16,
    pub pool_creator_off: u16,
    pub pool_base_mint_off: u16,
    pub pool_base_reserve_off: u16,
    pub pool_quote_reserve_off: u16,
    /// 配置账户偏移；0 表示该表不校验该项
    pub cfg_leftover_off: u16,
    pub cfg_threshold_off: u16,
    pub cfg_supply_off: u16,
    /// 配置表里起始费率（`cliff_fee_numerator`，1e9 记 100%）的偏移。
    /// 落库时按这个偏移读配置表真值，和合约常量对一遍，而不是把常量抄进表里再自比。
    pub cfg_fee_off: u16,
}

#[derive(Accounts)]
#[instruction(args: AllowCurveArgs)]
pub struct AllowCurve<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = admin @ FairError::Unauthorized)]
    pub config: Account<'info, Config>,

    /// CHECK: 白名单目标程序，仅校验可执行
    pub dbc_program: UncheckedAccount<'info>,

    /// CHECK: 白名单目标配置账户，仅作为种子与读取源
    pub dbc_config: UncheckedAccount<'info>,

    #[account(
        init,
        payer = admin,
        space = 8 + AllowedCurve::INIT_SPACE,
        seeds = [ALLOWED_CURVE_SEED, dbc_program.key().as_ref(), dbc_config.key().as_ref()],
        bump
    )]
    pub allowed_curve: Account<'info, AllowedCurve>,

    pub system_program: Program<'info, System>,
}

pub fn allow_curve(ctx: Context<AllowCurve>, args: AllowCurveArgs) -> Result<()> {
    require!(ctx.accounts.dbc_program.executable, FairError::InvalidParameter);
    require!(
        args.pool_seed_len > 0 && args.pool_seed_len as usize <= 8,
        FairError::InvalidParameter
    );
    // base mint 的偏移落在 Anchor 判别子（8 字节）里就永远是错的，落库前拦掉。
    require!(args.pool_base_mint_off >= 8, FairError::InvalidParameter);
    // 所有偏移必填：留 0 就等于「这一项不校验」，那所谓严格验证就退化成管理员的填写习惯。
    // 阈值、总量、leftover、起始费率、池 config / creator / 两份 reserve 全部非零，才允许落库。
    require!(
        args.pool_config_off > 0
            && args.pool_creator_off > 0
            && args.pool_base_mint_off > 0
            && args.pool_base_reserve_off > 0
            && args.pool_quote_reserve_off > 0
            && args.cfg_leftover_off > 0
            && args.cfg_threshold_off > 0
            && args.cfg_supply_off > 0
            && args.cfg_fee_off > 0,
        FairError::InvalidParameter
    );
    require!(
        *ctx.accounts.dbc_config.owner == ctx.accounts.dbc_program.key(),
        FairError::CurveOwnerMismatch
    );

    // 费率不自我循环：读目标配置表里的真实起始费率，与合约常量对一遍。
    // 表里收的不是 1.5%、我们却对外宣传 1.5%，那是骗人；不一致就在落库这一刻拦下来。
    let cfg_data = ctx.accounts.dbc_config.try_borrow_data()?;
    let fee_off = args.cfg_fee_off as usize;
    require!(cfg_data.len() >= fee_off + 8, FairError::InvalidParameter);
    let mut fee_buf = [0u8; 8];
    fee_buf.copy_from_slice(&cfg_data[fee_off..fee_off + 8]);
    let fee_num = u64::from_le_bytes(fee_buf);
    drop(cfg_data);
    let expected_fee_num = (FEE_BPS_CURVE as u64)
        .checked_mul(DBC_FEE_DENOMINATOR / 10_000)
        .ok_or(FairError::InvalidParameter)?;
    require!(fee_num == expected_fee_num, FairError::CurveFeeMismatch);

    let a = &mut ctx.accounts.allowed_curve;
    a.dbc_program = ctx.accounts.dbc_program.key();
    a.dbc_config = ctx.accounts.dbc_config.key();
    a.pool_seed = args.pool_seed;
    a.pool_seed_len = args.pool_seed_len;
    a.sort_desc = args.sort_desc;
    a.pool_config_off = args.pool_config_off;
    a.pool_creator_off = args.pool_creator_off;
    a.pool_base_mint_off = args.pool_base_mint_off;
    a.pool_base_reserve_off = args.pool_base_reserve_off;
    a.pool_quote_reserve_off = args.pool_quote_reserve_off;
    a.cfg_leftover_off = args.cfg_leftover_off;
    a.cfg_threshold_off = args.cfg_threshold_off;
    a.cfg_supply_off = args.cfg_supply_off;
    a.cfg_fee_off = args.cfg_fee_off;

    // 经济参数不接受调用方输入，一律写合约常量：这张表就是"我们宣传的那套参数"。
    // 其中曲线阶段费率在上面已经跟目标配置表的真值对过，写进来的常量不是自说自话。
    // 曲线/进池/锁仓三个比例**不登记**：DBC 配置账户里没有 `swap_base_amount`，
    // 链上读不到就不该在链上写一个假的。比例口径见 `create-configs.mjs` 的离线断言。
    a.fee_bps_curve = FEE_BPS_CURVE;
    a.fee_bps_post = FEE_BPS_POST;

    a.active = true;
    a.bump = ctx.bumps.allowed_curve;

    emit!(CurveAllowed {
        dbc_program: a.dbc_program,
        dbc_config: a.dbc_config,
    });
    Ok(())
}

#[derive(Accounts)]
pub struct ToggleCurve<'info> {
    pub admin: Signer<'info>,

    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = admin @ FairError::Unauthorized)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [ALLOWED_CURVE_SEED, allowed_curve.dbc_program.as_ref(), allowed_curve.dbc_config.as_ref()],
        bump = allowed_curve.bump
    )]
    pub allowed_curve: Account<'info, AllowedCurve>,
}

/// 停用/启用一行白名单。换表的可审计路径就是：先 stop 旧行 → 建新行 → 两步都留事件。
/// 不提供"原地改偏移"的指令，这样任何一次参数域变更在链上都是可追溯的两条记录。
pub fn set_curve_active(ctx: Context<ToggleCurve>, active: bool) -> Result<()> {
    ctx.accounts.allowed_curve.active = active;
    emit!(CurveToggled {
        dbc_program: ctx.accounts.allowed_curve.dbc_program,
        dbc_config: ctx.accounts.allowed_curve.dbc_config,
        active,
    });
    Ok(())
}

#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct AllowDammArgs {
    /// 池账户偏移（全部强制非零，0 等于「这一项不校验」）
    pub pool_cliff_fee_off: u16,
    pub pool_token_a_mint_off: u16,
    pub pool_token_b_mint_off: u16,
    pub pool_token_a_vault_off: u16,
    pub pool_token_b_vault_off: u16,
    pub pool_collect_fee_mode_off: u16,
    pub pool_creator_off: u16,
    /// position 账户偏移
    pub position_pool_off: u16,
    pub position_locked_liq_off: u16,
    /// 这一代池子应有的费率分子（1e9 = 100%）与 collect_fee_mode 取值
    pub expected_pool_fee: u64,
    pub collect_fee_mode_only_b: u8,
    /// 四条 CPI 的判别子，全部强制非零
    pub disc_swap: [u8; 8],
    pub disc_add_liquidity: [u8; 8],
    pub disc_permanent_lock: [u8; 8],
    pub disc_claim_fee: [u8; 8],
}

#[derive(Accounts)]
pub struct AllowDamm<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = admin @ FairError::Unauthorized)]
    pub config: Account<'info, Config>,

    /// CHECK: 白名单目标程序，仅校验可执行
    pub damm_program: UncheckedAccount<'info>,

    /// CHECK: 该 DAMM 程序下的迁移配置（cp-amm 的 pool config），派生迁移目标池用
    pub damm_migration_config: UncheckedAccount<'info>,

    /// CHECK: DBC 程序，只用来现场推导 `pool_authority` 与配置里的
    /// `pool_creator_authority` 比对（证明这张配置只让 DBC 建池）
    pub dbc_program: UncheckedAccount<'info>,

    #[account(
        init,
        payer = admin,
        space = 8 + AllowedDamm::INIT_SPACE,
        // 一个 program 下可以登记多张迁移配置：seed 里带上 config，
        // 于是「哪条记录」和「哪张 config」在地址层面就绑死，字段被改也解不出同一个地址。
        seeds = [ALLOWED_DAMM_SEED, damm_program.key().as_ref(), damm_migration_config.key().as_ref()],
        bump
    )]
    pub allowed_damm: Account<'info, AllowedDamm>,

    pub system_program: Program<'info, System>,
}

pub fn allow_damm(ctx: Context<AllowDamm>, args: AllowDammArgs) -> Result<()> {
    require!(ctx.accounts.damm_program.executable, FairError::InvalidParameter);
    require!(ctx.accounts.dbc_program.executable, FairError::InvalidParameter);
    // 迁移配置必须是这个 DAMM 程序下的**真 Config**，且它的 `pool_creator_authority`
    // 就是这张 `dbc_program` 的 `pool_authority`：登记这一刻就把「只允许 DBC 建池」
    // 钉进白名单，而不是等到绑池时才发现配错了对象。
    {
        let cfg_data = ctx.accounts.damm_migration_config.try_borrow_data()?;
        verify_damm_config_guarded(
            &ctx.accounts.damm_program.key(),
            &ctx.accounts.damm_migration_config.key(),
            ctx.accounts.damm_migration_config.key,
            &ctx.accounts.damm_migration_config.owner,
            &cfg_data,
            ctx.accounts.dbc_program.key,
        )?;
    }
    // 偏移必填：留 0 就等于「这一项不校验」。与 `allow_curve` 同一口径 ——
    // 一旦允许留空，所谓严格验证就退化成管理员的填写习惯。
    require!(
        args.pool_cliff_fee_off > 0
            && args.pool_token_a_mint_off > 0
            && args.pool_token_b_mint_off > 0
            && args.pool_token_a_vault_off > 0
            && args.pool_token_b_vault_off > 0
            && args.pool_collect_fee_mode_off > 0
            && args.pool_creator_off > 0
            && args.position_pool_off > 0
            && args.position_locked_liq_off > 0,
        FairError::InvalidParameter
    );
    // 费率与判别子同样不允许「管理员填什么就是什么」：
    // A2（2026-12-10 红字决定）：迁移后 0.5% 由 `FEE_BPS_POST` 推出来的常量钉死，
    //   池账户里按 1e9 记 100%，所以这里必须是 5,000,000；collect_fee_mode 只能是 OnlyB。
    //   白皮书写的「迁移后 0.5% 是编译期常量、没有修改入口」从这一刻起对得上代码。
    require!(
        args.expected_pool_fee == DAMM_POOL_FEE_NUMERATOR
            && args.collect_fee_mode_only_b == DAMM_COLLECT_FEE_MODE_ONLY_B,
        FairError::InvalidParameter
    );
    // A3 方案二（红字选定）：四条 CPI 判别子写死，登记时必须逐位等于常量。
    //   白名单仍按 (program, migration_config) 登记，换 AMM 程序只要新增一条记录、不用升级合约；
    //   但「调哪条指令」不再由管理员决定，调不到 remove_liquidity 这类能取走永久锁仓流动性的指令。
    require!(
        args.disc_swap == DAMM_DISC_SWAP
            && args.disc_add_liquidity == DAMM_DISC_ADD_LIQUIDITY
            && args.disc_permanent_lock == DAMM_DISC_PERMANENT_LOCK
            && args.disc_claim_fee == DAMM_DISC_CLAIM_FEE,
        FairError::InvalidParameter
    );

    let a = &mut ctx.accounts.allowed_damm;
    a.program = ctx.accounts.damm_program.key();
    a.migration_config = ctx.accounts.damm_migration_config.key();
    a.pool_cliff_fee_off = args.pool_cliff_fee_off;
    a.pool_token_a_mint_off = args.pool_token_a_mint_off;
    a.pool_token_b_mint_off = args.pool_token_b_mint_off;
    a.pool_token_a_vault_off = args.pool_token_a_vault_off;
    a.pool_token_b_vault_off = args.pool_token_b_vault_off;
    a.pool_collect_fee_mode_off = args.pool_collect_fee_mode_off;
    a.pool_creator_off = args.pool_creator_off;
    a.position_pool_off = args.position_pool_off;
    a.position_locked_liq_off = args.position_locked_liq_off;
    a.expected_pool_fee = args.expected_pool_fee;
    a.collect_fee_mode_only_b = args.collect_fee_mode_only_b;
    a.disc_swap = args.disc_swap;
    a.disc_add_liquidity = args.disc_add_liquidity;
    a.disc_permanent_lock = args.disc_permanent_lock;
    a.disc_claim_fee = args.disc_claim_fee;
    a.active = true;
    a.bump = ctx.bumps.allowed_damm;
    // A5：登记与开关是同一层级的管理动作，两边都要留痕；
    // 之前只有 `set_damm_active` 发事件，新增/覆盖记录在链上完全静默。
    emit!(DammAllowed {
        program: a.program,
        migration_config: a.migration_config,
        expected_pool_fee: a.expected_pool_fee,
        collect_fee_mode_only_b: a.collect_fee_mode_only_b,
    });
    Ok(())
}

#[derive(Accounts)]
pub struct ToggleDamm<'info> {
    pub admin: Signer<'info>,

    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = admin @ FairError::Unauthorized)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [ALLOWED_DAMM_SEED, allowed_damm.program.as_ref(), allowed_damm.migration_config.as_ref()],
        bump = allowed_damm.bump
    )]
    pub allowed_damm: Account<'info, AllowedDamm>,
}

pub fn set_damm_active(ctx: Context<ToggleDamm>, active: bool) -> Result<()> {
    ctx.accounts.allowed_damm.active = active;
    emit!(DammToggled {
        program: ctx.accounts.allowed_damm.program,
        migration_config: ctx.accounts.allowed_damm.migration_config,
        active,
    });
    Ok(())
}

#[event]
pub struct CurveAllowed {
    pub dbc_program: Pubkey,
    pub dbc_config: Pubkey,
}

#[event]
pub struct CurveToggled {
    pub dbc_program: Pubkey,
    pub dbc_config: Pubkey,
    pub active: bool,
}

#[event]
pub struct DammAllowed {
    pub program: Pubkey,
    pub migration_config: Pubkey,
    pub expected_pool_fee: u64,
    pub collect_fee_mode_only_b: u8,
}

#[event]
pub struct DammToggled {
    pub program: Pubkey,
    /// 一个 program 下可以有多条记录，事件里必须带上是哪一张配置，否则链下对不上。
    pub migration_config: Pubkey,
    pub active: bool,
}

// ---------------------------------------------------------------------------
// External 出口登记（2026-12-13 P0-01）
// ---------------------------------------------------------------------------

#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct AllowExitArgs {
    /// destination 的 owner program。三条出路设计已定：External 出口必须是
    /// 某个程序持有的 PDA，owner 必须是程序 ID，不能是 System program（普通钱包）。
    pub owner_program: Pubkey,
}

#[derive(Accounts)]
pub struct AllowExit<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = admin @ FairError::Unauthorized)]
    pub config: Account<'info, Config>,

    /// CHECK: 85% 的唯一收款地址。三条出路设计已定：External 必须是程序持有的 PDA。
    pub destination: UncheckedAccount<'info>,

    #[account(
        init,
        payer = admin,
        space = 8 + AllowedExit::INIT_SPACE,
        // 地址由 destination 派生：登记哪一枚账户、就只放行哪一枚，
        // 不存在「同 owner 的别的账户也能收款」的模糊地带。
        seeds = [ALLOWED_EXIT_SEED, destination.key().as_ref()],
        bump
    )]
    pub allowed_exit: Account<'info, AllowedExit>,

    pub system_program: Program<'info, System>,
}

pub fn allow_exit(ctx: Context<AllowExit>, args: AllowExitArgs) -> Result<()> {
    let dest = &ctx.accounts.destination;
    let owner = *dest.owner;
    require!(
        owner == args.owner_program,
        FairError::InvalidParameter
    );
    // 出口账户必须是一枚「活账户」：可执行程序账户不行（升级权可直接提走余额），
    // 本协议自有账户不行（等于把 85% 绕回协议），代币账户不行（authority 可关闭并取走租金），
    // 升级加载器 / ProgramData 不行。
    require!(!dest.executable, FairError::InvalidParameter);
    require!(
        !token_like_owner(&owner) && owner != crate::ID && !loader_owned(&owner),
        FairError::InvalidParameter
    );
    // 三条出路设计已定：External 出口必须是程序持有的 PDA，普通钱包（System-owned）一律不接受。
    // 由程序持有的账户不能靠「关户」把余额取走（多数程序账户由代码约束），也比单个私钥更难被单点攻破。
    require!(
        owner != anchor_lang::system_program::ID,
        FairError::InvalidParameter
    );
    // 程序持有的 PDA 必须是租金豁免的活账户，否则随时可能被关掉。
    require!(
        anchor_lang::solana_program::rent::Rent::get()?
            .is_exempt(dest.lamports(), dest.data_len()),
        FairError::InvalidParameter
    );

    let a = &mut ctx.accounts.allowed_exit;
    a.destination = dest.key();
    a.owner_program = owner;
    a.active = true;
    a.bump = ctx.bumps.allowed_exit;
    emit!(ExitAllowed {
        destination: a.destination,
        owner_program: a.owner_program,
    });
    Ok(())
}

#[derive(Accounts)]
pub struct ToggleExit<'info> {
    pub admin: Signer<'info>,

    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = admin @ FairError::Unauthorized)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [ALLOWED_EXIT_SEED, allowed_exit.destination.as_ref()],
        bump = allowed_exit.bump
    )]
    pub allowed_exit: Account<'info, AllowedExit>,
}

pub fn set_exit_active(ctx: Context<ToggleExit>, active: bool) -> Result<()> {
    ctx.accounts.allowed_exit.active = active;
    emit!(ExitToggled {
        destination: ctx.accounts.allowed_exit.destination,
        active,
    });
    Ok(())
}

#[event]
pub struct ExitAllowed {
    pub destination: Pubkey,
    pub owner_program: Pubkey,
}

#[event]
pub struct ExitToggled {
    pub destination: Pubkey,
    pub active: bool,
}
