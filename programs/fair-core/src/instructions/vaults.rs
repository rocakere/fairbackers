use anchor_lang::prelude::*;
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_interface::{Mint, TokenAccount, TokenInterface};

use crate::constants::*;
use crate::errors::FairError;
use crate::state::Config;
use crate::utils::transfer_signed;

/// Linear release of the 5% reserve: a 180-day cliff, then release completes over 480 days.
#[derive(Accounts)]
pub struct HarvestDevVesting<'info> {
    #[account(mut, seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(address = config.mother_mint @ FairError::MotherMintMissing)]
    pub mother_mint: InterfaceAccount<'info, Mint>,

    /// CHECK: owner of the 5%, a derived PDA whose ATA receives the leftover from the curve program
    #[account(
        seeds = [DEV_VAULT_SEED],
        bump,
        address = config.dev_vault @ FairError::VaultMismatch
    )]
    pub dev_vault: UncheckedAccount<'info>,

    /// The account that actually holds the 50,000,000, owned by dev_vault.
    #[account(
        mut,
        associated_token::mint = mother_mint,
        associated_token::authority = dev_vault,
        associated_token::token_program = token_program
    )]
    pub dev_vault_ata: InterfaceAccount<'info, TokenAccount>,

    /// The beneficiary itself. init_if_needed needs it as an account when creating accounts, since the CPA needs the authority's AccountInfo, so it is listed separately with its address fixed in config; this way it cannot be used to open accounts for arbitrary addresses. CHECK: the address is locked by config.dev_beneficiary and its data is not read


    #[account(address = config.dev_beneficiary @ FairError::InvalidParameter)]
    pub dev_beneficiary: UncheckedAccount<'info>,

    /// The ATA that actually receives the 5%. Changed to init_if_needed because the beneficiary may never have held the mother token, and requiring an existing account would leave the first claim blocked on manual account creation by operations. The payer for creating it comes from the caller, since a PDA cannot front it, but the authority is pinned by the account above, so it can never be used to open accounts for arbitrary addresses.



    #[account(
        init_if_needed,
        payer = payer,
        associated_token::mint = mother_mint,
        associated_token::authority = dev_beneficiary,
        associated_token::token_program = token_program
    )]
    pub beneficiary_ata: InterfaceAccount<'info, TokenAccount>,

    #[account(mut)]
    pub payer: Signer<'info>,

    pub token_program: Interface<'info, TokenInterface>,

    pub associated_token_program: Program<'info, AssociatedToken>,

    pub system_program: Program<'info, System>,
}

pub fn harvest_dev_vesting(ctx: Context<HarvestDevVesting>) -> Result<()> {
    let config = &ctx.accounts.config;
    require!(!config.paused, FairError::Paused);
    require!(config.mother_created_at > 0, FairError::VestingNotStarted);

    let now = Clock::get()?.unix_timestamp;
    let elapsed = now
        .checked_sub(config.mother_created_at)
        .ok_or(FairError::MathOverflow)?
        .checked_sub(DEV_CLIFF_SECS)
        .unwrap_or(-1);
    require!(elapsed > 0, FairError::VestingNotStarted);

    // Stepped release: one tranche per full DEV_PERIOD_SECS (total / DEV_PERIODS each), and everything is released after 10 tranches. This is not continuous linear release: at any moment inside a period the claimable total stays at the previous whole tranche.

    let total = (TOKEN_TOTAL_SUPPLY as u128 * DEV_RESERVE_BPS as u128 / BPS_DENOM as u128) as u64;
    let periods = ((elapsed / DEV_PERIOD_SECS) as u64).min(DEV_PERIODS);
    let vested: u64 = (total as u128 * periods as u128 / DEV_PERIODS as u128) as u64;

    let claimable = vested.saturating_sub(config.dev_released);
    require!(claimable > 0, FairError::VestingNothingClaimable);

    let bump = ctx.bumps.dev_vault;
    let seeds: &[&[u8]] = &[DEV_VAULT_SEED, &[bump]];
    let signer: &[&[&[u8]]] = &[seeds];

    transfer_signed(
        &ctx.accounts.token_program.to_account_info(),
        &ctx.accounts.dev_vault_ata.to_account_info(),
        &ctx.accounts.beneficiary_ata.to_account_info(),
        &ctx.accounts.dev_vault.to_account_info(),
        claimable,
        signer,
    )?;

    ctx.accounts.config.dev_released = config.dev_released.saturating_add(claimable);

    emit!(DevVestingReleased {
        amount: claimable,
        released_total: ctx.accounts.config.dev_released,
    });
    Ok(())
}

/// Operations vault: one tenth of the SOL is collected straight to the operations multisig, triggerable by anyone, with the destination fixed in config.ops_owner.
#[derive(Accounts)]
pub struct SweepOpsVault<'info> {
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    /// CHECK: operations vault (a System-owned PDA with zero data, from which only the system program can transfer with a signature)
    #[account(mut, address = config.ops_vault @ FairError::VaultMismatch)]
    pub ops_vault: UncheckedAccount<'info>,

    /// CHECK: the operations multisig recipient address, fixed in config
    #[account(mut, address = config.ops_owner @ FairError::VaultMismatch)]
    pub ops_owner: UncheckedAccount<'info>,

    pub system_program: Program<'info, System>,
}

pub fn sweep_ops_vault(ctx: Context<SweepOpsVault>) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    let src = ctx.accounts.ops_vault.to_account_info();
    let amount = src.lamports();
    require!(amount > 0, FairError::InsufficientVaultBalance);

    // The vault is a System-owned PDA with zero data, so editing its lamports directly is rejected by the runtime (ExternalAccountLamportSpend). Only a system transfer signed by the PDA can move money out.

    let (vault_key, vault_bump) = Pubkey::find_program_address(&[OPS_VAULT_SEED], &crate::ID);
    require_keys_eq!(vault_key, src.key(), FairError::VaultMismatch);
    let seeds: &[&[u8]] = &[OPS_VAULT_SEED, &[vault_bump]];
    let signer: &[&[&[u8]]] = &[seeds];
    anchor_lang::solana_program::program::invoke_signed(
        &anchor_lang::solana_program::system_instruction::transfer(
            &vault_key,
            &ctx.accounts.ops_owner.key(),
            amount,
        ),
        &[
            src.clone(),
            ctx.accounts.ops_owner.to_account_info(),
            ctx.accounts.system_program.to_account_info(),
        ],
        signer,
    )?;

    emit!(OpsSwept { amount });
    Ok(())
}

#[event]
pub struct DevVestingReleased {
    pub amount: u64,
    pub released_total: u64,
}

#[event]
pub struct OpsSwept {
    pub amount: u64,
}
