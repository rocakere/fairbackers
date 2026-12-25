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
    /// Legacy field, once used to decide the order of the two mints when deriving the pool address. Both orders are accepted now, and it is kept only so the argument layout of existing callers does not break.

    pub sort_desc: bool,
    /// Pool account offsets
    pub pool_config_off: u16,
    pub pool_creator_off: u16,
    pub pool_base_mint_off: u16,
    pub pool_base_reserve_off: u16,
    pub pool_quote_reserve_off: u16,
    /// Config account offsets; 0 means that check is skipped for this table
    pub cfg_leftover_off: u16,
    pub cfg_threshold_off: u16,
    pub cfg_supply_off: u16,
    /// Offset of the starting fee rate in the config table (cliff_fee_numerator, 1e9 recorded as 100%). At registration the real value is read at this offset and compared with the contract constant, instead of copying the constant into the table and comparing it with itself.

    pub cfg_fee_off: u16,
}

#[derive(Accounts)]
#[instruction(args: AllowCurveArgs)]
pub struct AllowCurve<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = admin @ FairError::Unauthorized)]
    pub config: Account<'info, Config>,

    /// CHECK: whitelisted target program, only checked to be executable
    pub dbc_program: UncheckedAccount<'info>,

    /// CHECK: whitelisted target config account, used only as a seed and read source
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
    // A base mint offset that lands inside the Anchor discriminator, the first 8 bytes, is always wrong and is rejected before the row is written.
    require!(args.pool_base_mint_off >= 8, FairError::InvalidParameter);
    // All offsets are mandatory: leaving 0 means this check is skipped, and strict validation would degrade into whatever the admin felt like filling in. Threshold, total supply, leftover, starting fee, pool config, creator and both reserves must all be non-zero before the row is written.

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

    // The fee does not compare against itself: the real starting fee is read from the target config table and compared with the contract constant. A table charging something other than the advertised 1.5% would be a lie, so a mismatch is rejected at this moment.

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

    // Economic parameters do not accept caller input and always come from contract constants: this table is the set of parameters we advertise. The curve-phase fee was already compared against the target config's real value above, so the constant written here is not a self-declaration. The curve, pool and lock ratios are not registered: DBC's config account has no swap_base_amount, and a value that cannot be read on-chain should not be written on-chain. The ratio convention lives in the offline assertions of create-configs.mjs.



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

/// Stop or resume a whitelist row. The auditable way to switch tables is: stop the old row, create the new one, and keep events for both steps. There is no edit-offsets-in-place instruction, so every parameter-domain change leaves two traceable records on-chain.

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
    /// Pool account offsets, all forced non-zero since 0 means that check is skipped
    pub pool_cliff_fee_off: u16,
    pub pool_token_a_mint_off: u16,
    pub pool_token_b_mint_off: u16,
    pub pool_token_a_vault_off: u16,
    pub pool_token_b_vault_off: u16,
    pub pool_collect_fee_mode_off: u16,
    pub pool_creator_off: u16,
    /// Position account offsets
    pub position_pool_off: u16,
    pub position_locked_liq_off: u16,
    /// Fee numerator this pool generation should carry (1e9 = 100%) together with the collect_fee_mode value
    pub expected_pool_fee: u64,
    pub collect_fee_mode_only_b: u8,
    /// Discriminators for the four CPIs, all forced non-zero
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

    /// CHECK: whitelisted target program, only checked to be executable
    pub damm_program: UncheckedAccount<'info>,

    /// CHECK: migration config under that DAMM program (the cp-amm pool config), used to derive the migration target pool
    pub damm_migration_config: UncheckedAccount<'info>,

    /// CHECK: DBC program, used only to derive pool_authority on the spot and compare it with pool_creator_authority in the config, proving that config only lets DBC create pools

    pub dbc_program: UncheckedAccount<'info>,

    #[account(
        init,
        payer = admin,
        space = 8 + AllowedDamm::INIT_SPACE,
        // Several migration configs can be registered under one program: the config is part of the seed, so which record and which config are bound at the address level, and a field change cannot derive the same address.

        seeds = [ALLOWED_DAMM_SEED, damm_program.key().as_ref(), damm_migration_config.key().as_ref()],
        bump
    )]
    pub allowed_damm: Account<'info, AllowedDamm>,

    pub system_program: Program<'info, System>,
}

pub fn allow_damm(ctx: Context<AllowDamm>, args: AllowDammArgs) -> Result<()> {
    require!(ctx.accounts.damm_program.executable, FairError::InvalidParameter);
    require!(ctx.accounts.dbc_program.executable, FairError::InvalidParameter);
    // The migration config must be a real Config under this DAMM program and its pool_creator_authority must be this dbc_program's pool_authority: the rule that only DBC may create the pool is pinned at registration time instead of surfacing as a mismatch when binding.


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
    // Offsets are mandatory: leaving 0 means that check is skipped. Same convention as allow_curve, because once blanks are allowed, strict validation degrades into the admin's filling habits.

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
    // Fees and discriminators also refuse admin-chooses-anything: decision A2 on 2026-12-10 pins the 0.5% post-migration fee to the constant derived from FEE_BPS_POST, recorded as 1e9 = 100% in the pool account, so this value must be 5,000,000, and collect_fee_mode may only be OnlyB. The whitepaper claim that the post-migration 0.5% is a compile-time constant with no modification entry matches the code from this point on.



    require!(
        args.expected_pool_fee == DAMM_POOL_FEE_NUMERATOR
            && args.collect_fee_mode_only_b == DAMM_COLLECT_FEE_MODE_ONLY_B,
        FairError::InvalidParameter
    );
    // Decision A3, option two: the four CPI discriminators are hardcoded and registration must match them exactly. Whitelisting still works by (program, migration_config), so switching AMM programs only needs a new record rather than a contract upgrade, but which instruction gets called is no longer up to the admin, so instructions such as remove_liquidity that could take the permanently locked liquidity cannot be reached.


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
    // Decision A5: registration and switching are the same class of administrative action and both must leave traces; previously only set_damm_active emitted an event and add or overwrite was silent on-chain.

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
    /// One program can have several records, so the event must carry which config it refers to, otherwise off-chain bookkeeping cannot match.
    pub migration_config: Pubkey,
    pub active: bool,
}

// ---------------------------------------------------------------------------
// External exit registration (2026-12-13 P0-01)
// ---------------------------------------------------------------------------

#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct AllowExitArgs {
    /// Owner program of the destination. The three-exit design is final: an External exit must be a PDA held by some program, its owner must be a program id and cannot be the System program, that is a plain wallet.

    pub owner_program: Pubkey,
}

#[derive(Accounts)]
pub struct AllowExit<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(seeds = [CONFIG_SEED], bump = config.bump, has_one = admin @ FairError::Unauthorized)]
    pub config: Account<'info, Config>,

    /// CHECK: the single 85% recipient. The three-exit design is final: External must be a program-held PDA.
    pub destination: UncheckedAccount<'info>,

    #[account(
        init,
        payer = admin,
        space = 8 + AllowedExit::INIT_SPACE,
        // The address is derived from the destination: whichever account is registered is the only one allowed, with no grey area where another account with the same owner could also receive.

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
    // The exit account must be a live account: an executable program account is out, since the upgrade authority can move the balance away; one of our own accounts is out, since it would route the 85% back into the protocol; a token account is out, since its authority can close it and take the rent; and an upgrade loader or ProgramData account is out.


    require!(!dest.executable, FairError::InvalidParameter);
    require!(
        !token_like_owner(&owner) && owner != crate::ID && !loader_owned(&owner),
        FairError::InvalidParameter
    );
    // The three-exit design is final: an External exit must be a program-held PDA, and plain System-owned wallets are never accepted. A program-held account cannot be closed to withdraw its balance, since most program accounts are constrained by code, and it is harder to compromise than a single private key.

    require!(
        owner != anchor_lang::system_program::ID,
        FairError::InvalidParameter
    );
    // A program-held PDA must be a rent-exempt live account, otherwise it can be closed at any time.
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
