use anchor_lang::prelude::*;

use crate::constants::*;
use crate::errors::FairError;
use crate::state::{AllowedCurve, AllowedDamm, Config};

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

    #[account(
        init,
        payer = admin,
        space = 8 + AllowedDamm::INIT_SPACE,
        seeds = [ALLOWED_DAMM_SEED, damm_program.key().as_ref()],
        bump
    )]
    pub allowed_damm: Account<'info, AllowedDamm>,

    pub system_program: Program<'info, System>,
}

pub fn allow_damm(ctx: Context<AllowDamm>) -> Result<()> {
    require!(ctx.accounts.damm_program.executable, FairError::InvalidParameter);
    // 迁移配置必须属于这个 DAMM 程序：否则拿它派生出来的池地址毫无意义，
    // 而 `bind_pool` 后面正是用它锚定「只能绑 DBC 迁移出来的那一个池」。
    require!(
        *ctx.accounts.damm_migration_config.owner == ctx.accounts.damm_program.key(),
        FairError::InvalidParameter
    );
    let a = &mut ctx.accounts.allowed_damm;
    a.program = ctx.accounts.damm_program.key();
    a.migration_config = ctx.accounts.damm_migration_config.key();
    a.active = true;
    a.bump = ctx.bumps.allowed_damm;
    Ok(())
}

#[derive(Accounts)]
pub struct ToggleDamm<'info> {
    pub admin: Signer<'info>,

    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = admin @ FairError::Unauthorized)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [ALLOWED_DAMM_SEED, allowed_damm.program.as_ref()],
        bump = allowed_damm.bump
    )]
    pub allowed_damm: Account<'info, AllowedDamm>,
}

pub fn set_damm_active(ctx: Context<ToggleDamm>, active: bool) -> Result<()> {
    ctx.accounts.allowed_damm.active = active;
    emit!(DammToggled {
        program: ctx.accounts.allowed_damm.program,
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
pub struct DammToggled {
    pub program: Pubkey,
    pub active: bool,
}
