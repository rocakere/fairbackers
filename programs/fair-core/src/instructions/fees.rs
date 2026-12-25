use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::invoke_signed;
use anchor_spl::associated_token::{
    create_idempotent, get_associated_token_address_with_program_id, AssociatedToken, Create,
};
use anchor_spl::token_interface::{Mint, TokenInterface};

use crate::constants::*;
use crate::errors::FairError;
use crate::state::{AllowedCurve, Config, ExitMode, TokenConfig};
use crate::utils::{close_account_signed, move_lamports, split_bps};

/// Curve-phase and post-migration fees both land in the token's own TokenConfig account, so money never mixes between tokens and anyone can trigger the split without permission.


fn claimable(ai: &AccountInfo) -> Result<u64> {
    let rent = Rent::get()?.minimum_balance(ai.data_len());
    Ok(ai.lamports().saturating_sub(rent))
}

#[derive(Accounts)]
pub struct SplitMotherFees<'info> {
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [TOKEN_CONFIG_SEED, token_config.mint.as_ref()],
        bump = token_config.bump,
        constraint = token_config.is_mother @ FairError::InvalidParameter
    )]
    pub token_config: Account<'info, TokenConfig>,

    /// CHECK: burn vault
    #[account(mut, address = config.burn_vault @ FairError::VaultMismatch)]
    pub burn_vault: UncheckedAccount<'info>,

    /// CHECK: dividend vault
    #[account(mut, address = config.dividend_vault @ FairError::VaultMismatch)]
    pub dividend_vault: UncheckedAccount<'info>,

    /// CHECK: liquidity vault
    #[account(mut, address = config.liq_vault @ FairError::VaultMismatch)]
    pub liq_vault: UncheckedAccount<'info>,

    /// CHECK: operations vault
    #[account(mut, address = config.ops_vault @ FairError::VaultMismatch)]
    pub ops_vault: UncheckedAccount<'info>,
}

pub fn split_mother_fees(ctx: Context<SplitMotherFees>) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);

    let src = ctx.accounts.token_config.to_account_info();
    let total = claimable(&src)?;
    require!(total > 0, FairError::NothingToSplit);

    let parts = split_bps(
        total,
        &[
            MOTHER_BURN_BPS,
            MOTHER_DIVIDEND_BPS,
            MOTHER_LIQ_BPS,
            MOTHER_OPS_BPS,
        ],
    );

    move_lamports(&src, &ctx.accounts.burn_vault.to_account_info(), parts[0])?;
    move_lamports(
        &src,
        &ctx.accounts.dividend_vault.to_account_info(),
        parts[1],
    )?;
    move_lamports(&src, &ctx.accounts.liq_vault.to_account_info(), parts[2])?;
    move_lamports(&src, &ctx.accounts.ops_vault.to_account_info(), parts[3])?;

    emit!(MotherFeesSplit {
        mint: ctx.accounts.token_config.mint,
        total,
        burn: parts[0],
        dividend: parts[1],
        liquidity: parts[2],
        ops: parts[3],
    });
    Ok(())
}

#[derive(Accounts)]
pub struct SplitChildFees<'info> {
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [TOKEN_CONFIG_SEED, token_config.mint.as_ref()],
        bump = token_config.bump,
        constraint = !token_config.is_mother @ FairError::InvalidParameter
    )]
    pub token_config: Account<'info, TokenConfig>,

    /// CHECK: burn vault (10% for a child token)
    #[account(mut, address = config.burn_vault @ FairError::VaultMismatch)]
    pub burn_vault: UncheckedAccount<'info>,

    /// CHECK: liquidity vault (5% for a child token)
    #[account(mut, address = config.liq_vault @ FairError::VaultMismatch)]
    pub liq_vault: UncheckedAccount<'info>,

    /// CHECK: destination of the 85%. In Creator mode it is the creator itself; in MotherLiquidity mode the liquidity vault; in External mode the external address the creator chose at launch, compared by address only. All three are hard-compared inside the instruction.

    #[account(mut)]
    pub creator_dest: UncheckedAccount<'info>,
}

pub fn split_child_fees(ctx: Context<SplitChildFees>) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);

    let tc = &ctx.accounts.token_config;
    let mint = tc.mint;

    // Hard comparison of the 85% exit: the address must be the only legal destination for that mode.
    let expected: Pubkey = match tc.exit_mode {
        ExitMode::Creator => tc.creator,
        ExitMode::MotherLiquidity => ctx.accounts.config.liq_vault,
        // External exit: the program account chosen by the creator at creation time, whose own logic decides how the money is used. Only the address is compared here, with no PDA derivation and no CPI notification, which is exactly the version 0 convention.

        ExitMode::External => tc.exit_program,
    };
    require_keys_eq!(
        ctx.accounts.creator_dest.key(),
        expected,
        FairError::InvalidExitMode
    );

    let src = ctx.accounts.token_config.to_account_info();
    let total = claimable(&src)?;
    require!(total > 0, FairError::NothingToSplit);

    let parts = split_bps(total, &[CHILD_CREATOR_BPS, CHILD_BURN_BPS, CHILD_LIQ_BPS]);

    move_lamports(&src, &ctx.accounts.creator_dest.to_account_info(), parts[0])?;
    move_lamports(&src, &ctx.accounts.burn_vault.to_account_info(), parts[1])?;
    move_lamports(&src, &ctx.accounts.liq_vault.to_account_info(), parts[2])?;

    emit!(ChildFeesSplit {
        mint,
        total,
        creator: parts[0],
        burn: parts[1],
        liquidity: parts[2],
    });
    Ok(())
}

#[event]
pub struct MotherFeesSplit {
    pub mint: Pubkey,
    pub total: u64,
    pub burn: u64,
    pub dividend: u64,
    pub liquidity: u64,
    pub ops: u64,
}

#[event]
pub struct ChildFeesSplit {
    pub mint: Pubkey,
    pub total: u64,
    pub creator: u64,
    pub burn: u64,
    pub liquidity: u64,
}

// ---------------------------------------------------------------- curve fee claim

/// Withdraw the 80% of fees earned during the curve phase from the curve pool into the token's own TokenConfig account.
///
/// Why this program must do it: the curve program only accepts the pool creator's signature, and the creator was replaced with the TokenConfig PDA, for which only this program can sign while a keeper cannot. Without this instruction the curve-phase money would sit in the pool forever with nobody able to take it.


///
/// Why the ATAs are rebuilt every time: the curve program requires the creator's base and WSOL ATAs to exist, and after claiming we close the WSOL ATA by unwrapping it into lamports, so the next claim would fail with AccountNotInitialized without re-creating it. Version 0 was hit by this once and the guard is carried over.


#[derive(Accounts)]
pub struct ClaimCurveFees<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [TOKEN_CONFIG_SEED, token_config.mint.as_ref()],
        bump = token_config.bump
    )]
    pub token_config: Account<'info, TokenConfig>,

    #[account(address = token_config.mint @ FairError::InvalidParameter)]
    pub mint: InterfaceAccount<'info, Mint>,

    #[account(
        seeds = [ALLOWED_CURVE_SEED, dbc_program.key().as_ref(), dbc_config.key().as_ref()],
        bump = allowed_curve.bump
    )]
    pub allowed_curve: Account<'info, AllowedCurve>,

    /// CHECK: curve program, compared against the whitelist only
    pub dbc_program: UncheckedAccount<'info>,

    /// CHECK: curve config table, compared against the whitelist only
    pub dbc_config: UncheckedAccount<'info>,

    /// CHECK: must be the pool recorded at registration
    #[account(mut)]
    pub dbc_pool: UncheckedAccount<'info>,

    /// CHECK: the curve program's pool authority PDA, derived and checked inside the instruction
    pub dbc_pool_authority: UncheckedAccount<'info>,

    /// CHECK: the curve program's event authority PDA, derived and checked inside the instruction
    pub dbc_event_authority: UncheckedAccount<'info>,

    /// CHECK: the pool's base vault (curve program PDA, derived and checked inside the instruction)
    #[account(mut)]
    pub base_vault: UncheckedAccount<'info>,

    /// CHECK: the pool's quote vault (same as above)
    #[account(mut)]
    pub quote_vault: UncheckedAccount<'info>,

    /// CHECK: the creator's base ATA, created in passing if missing
    #[account(mut)]
    pub creator_base_ata: UncheckedAccount<'info>,

    /// CHECK: the creator's WSOL ATA, created if missing and closed right after claiming
    #[account(mut)]
    pub creator_wsol_ata: UncheckedAccount<'info>,

    #[account(address = WSOL_MINT)]
    pub wsol_mint: InterfaceAccount<'info, Mint>,

    pub token_program: Interface<'info, TokenInterface>,
    pub quote_token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

pub fn claim_curve_fees(ctx: Context<ClaimCurveFees>) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);

    // Existing tokens keep operating regardless of the whitelist switch (active only gates new registrations and paused is the global stop).
    let a = &ctx.accounts.allowed_curve;
    require_keys_eq!(
        ctx.accounts.dbc_program.key(),
        a.dbc_program,
        FairError::DbcProgramMismatch
    );
    require_keys_eq!(
        ctx.accounts.dbc_config.key(),
        a.dbc_config,
        FairError::DbcConfigMismatch
    );
    require!(ctx.accounts.dbc_program.executable, FairError::DbcProgramMismatch);

    let mint_key = ctx.accounts.mint.key();
    let pool_key = ctx.accounts.dbc_pool.key();
    require_keys_eq!(
        ctx.accounts.token_config.curve_pool,
        pool_key,
        FairError::LaunchNotRecorded
    );
    require_keys_eq!(
        ctx.accounts.token_config.curve_config,
        a.dbc_config,
        FairError::DbcConfigMismatch
    );
    require!(
        ctx.accounts.dbc_pool.owner == &a.dbc_program,
        FairError::CurveOwnerMismatch
    );

    // The curve program's internal PDAs are always derived on the spot: when the whitelist switches program address these follow, with no literal left behind.
    let (pool_authority, _) =
        Pubkey::find_program_address(&[DBC_POOL_AUTHORITY_SEED], &a.dbc_program);
    let (event_authority, _) =
        Pubkey::find_program_address(&[DBC_EVENT_AUTHORITY_SEED], &a.dbc_program);
    let (base_vault, _) = Pubkey::find_program_address(
        &[DBC_TOKEN_VAULT_SEED, mint_key.as_ref(), pool_key.as_ref()],
        &a.dbc_program,
    );
    let (quote_vault, _) = Pubkey::find_program_address(
        &[DBC_TOKEN_VAULT_SEED, WSOL_MINT.as_ref(), pool_key.as_ref()],
        &a.dbc_program,
    );

    require_keys_eq!(
        ctx.accounts.dbc_pool_authority.key(),
        pool_authority,
        FairError::CurveShapeMismatch
    );
    require_keys_eq!(
        ctx.accounts.dbc_event_authority.key(),
        event_authority,
        FairError::CurveShapeMismatch
    );
    require_keys_eq!(
        ctx.accounts.base_vault.key(),
        base_vault,
        FairError::CurveShapeMismatch
    );
    require_keys_eq!(
        ctx.accounts.quote_vault.key(),
        quote_vault,
        FairError::CurveShapeMismatch
    );

    // The pool creator decides whose ATAs and whose signature are used: for the mother, creator = config PDA, transferred in step 5 of pool creation; for a child, creator = the token's own token_config PDA, since curve fees only accept the creator's signature and putting it under config would pool every child's money together and break the per-token 85% split.



    let tc_info = ctx.accounts.token_config.to_account_info();
    let config_info = ctx.accounts.config.to_account_info();
    let is_mother = ctx.accounts.token_config.is_mother;
    let creator_info = if is_mother {
        config_info.clone()
    } else {
        tc_info.clone()
    };
    let creator_key = creator_info.key();

    let base_ata = get_associated_token_address_with_program_id(
        &creator_key,
        &mint_key,
        ctx.accounts.token_program.key,
    );
    let wsol_ata = get_associated_token_address_with_program_id(
        &creator_key,
        &WSOL_MINT,
        ctx.accounts.quote_token_program.key,
    );
    require_keys_eq!(
        ctx.accounts.creator_base_ata.key(),
        base_ata,
        FairError::VaultMismatch
    );
    require_keys_eq!(
        ctx.accounts.creator_wsol_ata.key(),
        wsol_ata,
        FairError::VaultMismatch
    );

    let bump_arr = [ctx.accounts.config.bump];
    let seed_slice: &[&[u8]] = &[CONFIG_SEED, &bump_arr];
    let tc_bump_arr = [ctx.accounts.token_config.bump];
    let tc_seeds: &[&[u8]] = &[TOKEN_CONFIG_SEED, mint_key.as_ref(), &tc_bump_arr];
    let signers_vec: Vec<&[&[u8]]> = if is_mother {
        vec![seed_slice]
    } else {
        vec![tc_seeds]
    };
    let signer: &[&[&[u8]]] = signers_vec.as_slice();

    // ATA deposits follow whoever creates and pays: only when the ATA was really created in this call is that rent refunded in full to this payer, while an ATA that already existed, funded by someone else, produces no refund, so another party's deposit is never handed to the caller. The earlier fixed 165-byte deposit estimate was wrong, since a Token-2022 ATA may carry extensions and have a different length.


    let mut rent_paid: u64 = 0;

    rent_paid = rent_paid.saturating_add(ensure_ata(
        &ctx.accounts.associated_token_program.to_account_info(),
        &ctx.accounts.creator_base_ata.to_account_info(),
        &creator_info,
        &ctx.accounts.mint.to_account_info(),
        &ctx.accounts.payer.to_account_info(),
        &ctx.accounts.system_program.to_account_info(),
        &ctx.accounts.token_program.to_account_info(),
        signer,
    )?);
    rent_paid = rent_paid.saturating_add(ensure_ata(
        &ctx.accounts.associated_token_program.to_account_info(),
        &ctx.accounts.creator_wsol_ata.to_account_info(),
        &creator_info,
        &ctx.accounts.wsol_mint.to_account_info(),
        &ctx.accounts.payer.to_account_info(),
        &ctx.accounts.system_program.to_account_info(),
        &ctx.accounts.quote_token_program.to_account_info(),
        signer,
    )?);

    // The deposit was already spent above, so the snapshot is taken here: gross afterwards reflects only the fee plus the deposit recovered by closing.
    let before = tc_info.lamports();

    let mut data = Vec::with_capacity(24);
    data.extend_from_slice(&DBC_CLAIM_CREATOR_TRADING_FEE_DISC);
    data.extend_from_slice(&0u64.to_le_bytes()); // token side claims nothing: the fee is charged in quote only
    data.extend_from_slice(&u64::MAX.to_le_bytes()); // quote side claims everything

    let ix = Instruction {
        program_id: a.dbc_program,
        accounts: vec![
            AccountMeta::new_readonly(pool_authority, false),
            AccountMeta::new(pool_key, false),
            AccountMeta::new(base_ata, false),
            AccountMeta::new(wsol_ata, false),
            AccountMeta::new(base_vault, false),
            AccountMeta::new(quote_vault, false),
            AccountMeta::new_readonly(mint_key, false),
            AccountMeta::new_readonly(WSOL_MINT, false),
            AccountMeta::new_readonly(creator_key, true), // the creator itself (config PDA for the mother, token_config PDA for a child)
            AccountMeta::new_readonly(*ctx.accounts.token_program.key, false),
            AccountMeta::new_readonly(*ctx.accounts.quote_token_program.key, false),
            AccountMeta::new_readonly(event_authority, false),
            AccountMeta::new_readonly(a.dbc_program, false),
        ],
        data,
    };
    invoke_signed(
        &ix,
        &[
            ctx.accounts.dbc_program.to_account_info(),
            ctx.accounts.dbc_pool.to_account_info(),
            ctx.accounts.creator_base_ata.to_account_info(),
            ctx.accounts.creator_wsol_ata.to_account_info(),
            ctx.accounts.base_vault.to_account_info(),
            ctx.accounts.quote_vault.to_account_info(),
            ctx.accounts.mint.to_account_info(),
            ctx.accounts.wsol_mint.to_account_info(),
            creator_info.clone(),
            ctx.accounts.token_program.to_account_info(),
            ctx.accounts.quote_token_program.to_account_info(),
            ctx.accounts.dbc_event_authority.to_account_info(),
            ctx.accounts.dbc_pool_authority.to_account_info(),
        ],
        signer,
    )?;

    // Unwrap: the WSOL ATA is owned by the pool creator (config for the mother, token_config for a child) and the closing signature belongs to it as well; the money still lands in token_config, so which token the money belongs to does not change and the split instruction keeps reading only the token_config balance.


    close_account_signed(
        &ctx.accounts.quote_token_program.to_account_info(),
        &ctx.accounts.creator_wsol_ata.to_account_info(),
        &tc_info,
        &creator_info,
        signer,
    )?;

    // gross includes the deposit round-trip for an ATA created in this call; only the rent actually spent here is refunded to the caller, leaving token_config with just the real fee. No new ATA means no refund.

    let gross = tc_info.lamports().saturating_sub(before);
    let refund = rent_paid.min(gross);
    if refund > 0 {
        move_lamports(&tc_info, &ctx.accounts.payer.to_account_info(), refund)?;
    }
    let net = gross.saturating_sub(refund);

    emit!(CurveFeesClaimed {
        mint: mint_key,
        gross,
        net,
    });
    Ok(())
}

/// Create the ATA if missing and return the rent actually paid in this call, or 0 if it already existed. The previous claim closes the WSOL ATA, so this is not a one-off action.

pub(crate) fn ensure_ata<'info>(
    ata_program: &AccountInfo<'info>,
    ata: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    payer: &AccountInfo<'info>,
    system_program: &AccountInfo<'info>,
    token_program: &AccountInfo<'info>,
    signer: &[&[&[u8]]],
) -> Result<u64> {
    if ata.owner != &anchor_lang::system_program::ID {
        return Ok(0);
    }
    create_idempotent(CpiContext::new_with_signer(
        ata_program.clone(),
        Create {
            payer: payer.clone(),
            associated_token: ata.clone(),
            authority: authority.clone(),
            mint: mint.clone(),
            system_program: system_program.clone(),
            token_program: token_program.clone(),
        },
        signer,
    ))?;
    // After creation the account balance is exactly this ATA's real rent, with no need to guess from a hardcoded length.
    Ok(ata.lamports())
}

#[event]
pub struct CurveFeesClaimed {
    pub mint: Pubkey,
    pub gross: u64,
    pub net: u64,
}
