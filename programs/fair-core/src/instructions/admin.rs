use anchor_lang::prelude::*;

use crate::constants::*;
use crate::errors::FairError;
use crate::state::Config;

#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct InitConfigArgs {
    pub dev_beneficiary: Pubkey,
    pub ops_owner: Pubkey,
    pub dividend_authority: Pubkey,
    /// Buyback operator, the keeper hot key. A different role from ops_owner, the multisig that receives into the operations vault.
    pub ops: Pubkey,
}

#[derive(Accounts)]
pub struct InitializeConfig<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    /// CHECK: the current program itself, used to locate ProgramData; the address is hard-compared with crate::ID inside the instruction
    #[account(constraint = program.key() == crate::ID @ FairError::Unauthorized)]
    pub program: UncheckedAccount<'info>,

    /// CHECK: the current program's ProgramData, which must be owned by BPF Loader Upgradeable, and its upgrade_authority must equal this admin, otherwise initialization is rejected to prevent front-running.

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

    /// CHECK: a system account, used only as a SOL recipient
    #[account(seeds = [BURN_VAULT_SEED], bump)]
    pub burn_vault: UncheckedAccount<'info>,

    /// CHECK: a system account, used only as a SOL recipient
    #[account(seeds = [DIVIDEND_VAULT_SEED], bump)]
    pub dividend_vault: UncheckedAccount<'info>,

    /// CHECK: a system account, used only as a SOL recipient
    #[account(seeds = [LIQ_VAULT_SEED], bump)]
    pub liq_vault: UncheckedAccount<'info>,

    /// CHECK: a system account, used only as a SOL recipient
    #[account(seeds = [OPS_VAULT_SEED], bump)]
    pub ops_vault: UncheckedAccount<'info>,

    /// CHECK: destination of the 5% reserve, a derived PDA; only the address is registered and the account itself is used when the curve program writes to it
    #[account(seeds = [DEV_VAULT_SEED], bump)]
    pub dev_vault: UncheckedAccount<'info>,

    pub system_program: Program<'info, System>,
}

pub fn initialize_config(ctx: Context<InitializeConfig>, args: InitConfigArgs) -> Result<()> {
    // Front-running guard, present in version 0 and missing for a while in version 1: the initializer must be the current program's upgrade authority. It is read from chain rather than from the caller's declaration: the program account's programdata_address must equal the passed program_data, and program_data's upgrade_authority must equal this admin. Any failure rejects, so the window between deployment and initialization cannot be seized to take admin.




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
        require!(has_auth == 1, FairError::Unauthorized); // initialization is refused once the authority has been renounced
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

    // The 5% destination is fixed from day one: the curve program's table points leftover_receiver at this PDA and the tokens land in its ATA when the leftover is withdrawn. The address is derived by this program with no literal hardcoded.

    config.dev_vault = ctx.accounts.dev_vault.key();

    config.mother_created_at = 0;
    config.token_count = 0;
    // The dividend ledger starts at zero: no round has ever committed money.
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
    // Every step of the two-step handover leaves a trace; off-chain observers watching only config.admin cannot tell a normal handover from a front-run.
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
    // Pause and resume most needs to be visible immediately: the website's /api/status and the keeper both rely on it, and changing state without an event leaves them waiting for the next poll.

    emit!(PausedSet {
        paused,
        admin: ctx.accounts.config.admin,
    });
    Ok(())
}

/// Rotate the buyback operator. Buyback is the only path that spends vault money on its own timing; losing the hot key cannot hurt anyone's principal, since the money can only buy and burn the mother token and cannot be moved out, but a stall delays the burn schedule, so an immediate admin rotation sits beside set_ops_owner outside the two-step flow.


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
