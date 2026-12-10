use anchor_lang::prelude::*;

use crate::constants::*;
use crate::errors::FairError;
use crate::state::Config;

#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct InitConfigArgs {
    pub dev_beneficiary: Pubkey,
    pub ops_owner: Pubkey,
    pub dividend_authority: Pubkey,
    /// 回购执行人（keeper 热钥）。与 ops_owner（运营金库收款的多签）是两个角色。
    pub ops: Pubkey,
}

#[derive(Accounts)]
pub struct InitializeConfig<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    /// CHECK: 当前程序本体，用来定位 ProgramData；地址在指令内与 crate::ID 强比对
    #[account(constraint = program.key() == crate::ID @ FairError::Unauthorized)]
    pub program: UncheckedAccount<'info>,

    /// CHECK: 当前程序的 ProgramData，必须由 BPF Loader Upgradeable 持有；
    /// 其 upgrade_authority 必须等于本次 admin，否则初始化被拒（防抢跑）。
    #[account(
        constraint = program_data.owner == &anchor_lang::solana_program::bpf_loader_upgradeable::ID @ FairError::Unauthorized
    )]
    pub program_data: UncheckedAccount<'info>,

    #[account(
        init,
        payer = admin,
        space = 8 + Config::INIT_SPACE,
        seeds = [CONFIG_SEED],
        bump
    )]
    pub config: Account<'info, Config>,

    /// CHECK: 系统账户，仅作 SOL 收款地址
    #[account(seeds = [BURN_VAULT_SEED], bump)]
    pub burn_vault: UncheckedAccount<'info>,

    /// CHECK: 系统账户，仅作 SOL 收款地址
    #[account(seeds = [DIVIDEND_VAULT_SEED], bump)]
    pub dividend_vault: UncheckedAccount<'info>,

    /// CHECK: 系统账户，仅作 SOL 收款地址
    #[account(seeds = [LIQ_VAULT_SEED], bump)]
    pub liq_vault: UncheckedAccount<'info>,

    /// CHECK: 系统账户，仅作 SOL 收款地址
    #[account(seeds = [OPS_VAULT_SEED], bump)]
    pub ops_vault: UncheckedAccount<'info>,

    /// CHECK: 5% 预留的落点，PDA 派生；只登记地址，账户本身由曲线程序写入时使用
    #[account(seeds = [DEV_VAULT_SEED], bump)]
    pub dev_vault: UncheckedAccount<'info>,

    pub system_program: Program<'info, System>,
}

pub fn initialize_config(ctx: Context<InitializeConfig>, args: InitConfigArgs) -> Result<()> {
    // 抢跑护栏（版本 0 有、版本 1 曾漏）：初始化者必须是当前程序的升级权限持有人。
    // 不看调用者声明，直接从链上账户读：
    //   1) program 账户里记录 programdata_address，必须等于传进来的 program_data；
    //   2) program_data 里的 upgrade_authority 必须等于本次 admin。
    // 任何一条不满足都直接拒绝，部署后到初始化之间的窗口无法被人抢先占 admin。
    {
        let data = ctx.accounts.program.try_borrow_data()?;
        require!(data.len() >= 36, FairError::Unauthorized);
        let tag = u32::from_le_bytes(data[0..4].try_into().unwrap());
        require!(tag == 2, FairError::Unauthorized); // Program
        let pdata_addr = Pubkey::new_from_array(data[4..36].try_into().unwrap());
        require_keys_eq!(
            pdata_addr,
            ctx.accounts.program_data.key(),
            FairError::Unauthorized
        );
    }
    {
        let data = ctx.accounts.program_data.try_borrow_data()?;
        require!(data.len() >= 45, FairError::Unauthorized);
        let tag = u32::from_le_bytes(data[0..4].try_into().unwrap());
        require!(tag == 3, FairError::Unauthorized); // ProgramData
        let has_auth = data[12];
        require!(has_auth == 1, FairError::Unauthorized); // 权限已放弃则不许初始化
        let auth = Pubkey::new_from_array(data[13..45].try_into().unwrap());
        require_keys_eq!(auth, ctx.accounts.admin.key(), FairError::Unauthorized);
    }

    require!(
        args.dev_beneficiary != Pubkey::default()
            && args.ops_owner != Pubkey::default()
            && args.dividend_authority != Pubkey::default()
            && args.ops != Pubkey::default(),
        FairError::InvalidParameter
    );

    let config = &mut ctx.accounts.config;
    config.admin = ctx.accounts.admin.key();
    config.pending_admin = Pubkey::default();
    config.mother_mint = Pubkey::default();
    config.dev_beneficiary = args.dev_beneficiary;
    config.ops_owner = args.ops_owner;
    config.dividend_authority = args.dividend_authority;

    config.burn_vault = ctx.accounts.burn_vault.key();
    config.dividend_vault = ctx.accounts.dividend_vault.key();
    config.liq_vault = ctx.accounts.liq_vault.key();
    config.ops_vault = ctx.accounts.ops_vault.key();

    // 5% 的落点从第一天就固定：曲线程序建表时把 leftover_receiver 指到这个 PDA，
    // 提leftover 时代币落到它的 ATA。地址由本程序派生，不写死任何字面量。
    config.dev_vault = ctx.accounts.dev_vault.key();

    config.mother_created_at = 0;
    config.token_count = 0;
    // 分红账本从零起：没有任何一轮承诺过钱。
    config.dividend_outstanding = 0;
    config.paused = false;
    config.bump = ctx.bumps.config;
    config.ops = args.ops;

    Ok(())
}

#[derive(Accounts)]
pub struct AdminOnly<'info> {
    pub admin: Signer<'info>,

    #[account(mut, seeds = [CONFIG_SEED], bump = config.bump, has_one = admin @ FairError::Unauthorized)]
    pub config: Account<'info, Config>,
}

pub fn propose_admin(ctx: Context<AdminOnly>, new_admin: Pubkey) -> Result<()> {
    require!(new_admin != Pubkey::default(), FairError::InvalidParameter);
    let current = ctx.accounts.config.admin;
    ctx.accounts.config.pending_admin = new_admin;
    emit!(AdminProposed { current, pending: new_admin });
    Ok(())
}

#[derive(Accounts)]
pub struct AcceptAdmin<'info> {
    pub pending_admin: Signer<'info>,

    #[account(
        mut,
        seeds = [CONFIG_SEED],
        bump = config.bump,
        constraint = config.pending_admin == pending_admin.key() @ FairError::NoPendingAdmin
    )]
    pub config: Account<'info, Config>,
}

pub fn accept_admin(ctx: Context<AcceptAdmin>) -> Result<()> {
    let config = &mut ctx.accounts.config;
    let previous = config.admin;
    let current = config.pending_admin;
    config.admin = current;
    config.pending_admin = Pubkey::default();
    // 两步交接的每一步都留痕：链下只看 `config.admin` 的变化，分不清是正常交接还是被抢跑。
    emit!(AdminAccepted { previous, current });
    Ok(())
}

pub fn set_dividend_authority(ctx: Context<AdminOnly>, new_authority: Pubkey) -> Result<()> {
    require!(
        new_authority != Pubkey::default(),
        FairError::InvalidParameter
    );
    let previous = ctx.accounts.config.dividend_authority;
    ctx.accounts.config.dividend_authority = new_authority;
    emit!(DividendAuthoritySet { previous, current: new_authority });
    Ok(())
}

pub fn set_ops_owner(ctx: Context<AdminOnly>, new_owner: Pubkey) -> Result<()> {
    require!(new_owner != Pubkey::default(), FairError::InvalidParameter);
    let previous = ctx.accounts.config.ops_owner;
    ctx.accounts.config.ops_owner = new_owner;
    emit!(OpsOwnerSet { previous, current: new_owner });
    Ok(())
}

pub fn set_paused(ctx: Context<AdminOnly>, paused: bool) -> Result<()> {
    ctx.accounts.config.paused = paused;
    // 暂停/恢复是最需要被外部立刻看见的一条：官网 /api/status 与 keeper 都靠它，
    // 只改链上状态不发事件，链下要等下一次轮询才知道。
    emit!(PausedSet {
        paused,
        admin: ctx.accounts.config.admin,
    });
    Ok(())
}

/// 轮换回购执行人。回购是唯一一条「按自己的时机花金库钱」的路径，
/// 热钥丢了不会伤到任何人的本金（钱只能买母币销毁、转不走），但停摆会耽误销毁节奏，
/// 所以留一个 admin 两步之外的即时换人权，与 `set_ops_owner` 同级。
pub fn set_ops(ctx: Context<AdminOnly>, new_ops: Pubkey) -> Result<()> {
    require!(new_ops != Pubkey::default(), FairError::InvalidParameter);
    let previous = ctx.accounts.config.ops;
    ctx.accounts.config.ops = new_ops;
    emit!(OpsSet { previous, current: new_ops });
    Ok(())
}

#[event]
pub struct AdminProposed {
    pub current: Pubkey,
    pub pending: Pubkey,
}

#[event]
pub struct AdminAccepted {
    pub previous: Pubkey,
    pub current: Pubkey,
}

#[event]
pub struct DividendAuthoritySet {
    pub previous: Pubkey,
    pub current: Pubkey,
}

#[event]
pub struct OpsOwnerSet {
    pub previous: Pubkey,
    pub current: Pubkey,
}

#[event]
pub struct PausedSet {
    pub paused: bool,
    pub admin: Pubkey,
}

#[event]
pub struct OpsSet {
    pub previous: Pubkey,
    pub current: Pubkey,
}
