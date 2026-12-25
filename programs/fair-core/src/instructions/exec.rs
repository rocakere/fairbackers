//! Hand-rolled AMM instructions. Discriminators and account order follow the external program itself, and no external address appears here: target programs always come from whitelist accounts.


use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::invoke_signed;
use anchor_spl::associated_token::{get_associated_token_address_with_program_id, AssociatedToken};
use anchor_spl::token_interface::{Mint, TokenAccount, TokenInterface};

use crate::constants::*;
use crate::errors::FairError;
use crate::instructions::fees::ensure_ata;
use crate::state::{AllowedDamm, Config, TokenConfig};
use crate::utils::{burn_signed, close_account_signed, damm_pool_min_out, move_lamports, verify_damm_pool};

// External program instruction discriminators. They are no longer hardcoded: the four values are registered with the whitelist record (AllowedDamm::disc_*), so an ABI change only needs a new record and the bytecode stays put.


const IX_SYNC_NATIVE: u8 = 17;

fn rix(program: Pubkey, data: Vec<u8>, accounts: Vec<AccountMeta>) -> Instruction {
    Instruction {
        program_id: program,
        accounts,
        data,
    }
}

fn swap_ix(
    disc: [u8; 8],
    program: Pubkey,
    pool_authority: Pubkey,
    pool: Pubkey,
    input: Pubkey,
    output: Pubkey,
    vault_a: Pubkey,
    vault_b: Pubkey,
    mint_a: Pubkey,
    mint_b: Pubkey,
    payer: Pubkey,
    prog_a: Pubkey,
    prog_b: Pubkey,
    event_authority: Pubkey,
    amount_in: u64,
    min_out: u64,
) -> Instruction {
    let mut data = Vec::with_capacity(24);
    data.extend_from_slice(&disc);
    data.extend_from_slice(&amount_in.to_le_bytes());
    data.extend_from_slice(&min_out.to_le_bytes());
    rix(
        program,
        data,
        vec![
            AccountMeta::new_readonly(pool_authority, false),
            AccountMeta::new(pool, false),
            AccountMeta::new(input, false),
            AccountMeta::new(output, false),
            AccountMeta::new(vault_a, false),
            AccountMeta::new(vault_b, false),
            AccountMeta::new_readonly(mint_a, false),
            AccountMeta::new_readonly(mint_b, false),
            AccountMeta::new_readonly(payer, true),
            AccountMeta::new_readonly(prog_a, false),
            AccountMeta::new_readonly(prog_b, false),
            // referral_token_account: the program id is used as a placeholder when no referrer is involved (cp-amm's None convention).
            AccountMeta::new_readonly(program, false),
            AccountMeta::new_readonly(event_authority, false),
            AccountMeta::new_readonly(program, false),
        ],
    )
}

fn sync_native_ix(token_program: Pubkey, account: Pubkey) -> Instruction {
    rix(
        token_program,
        vec![IX_SYNC_NATIVE],
        vec![AccountMeta::new(account, false)],
    )
}

/// Read (mint, amount) from the raw data of the pool's two vaults: SPL and Token-2022 base layout puts mint at 0..32 and amount at 64..72 (u64 LE).

fn vault_mint_and_amount(vault: &UncheckedAccount) -> Result<(Pubkey, u64)> {
    let data = vault.try_borrow_data()?;
    require!(data.len() >= WSOL_ACCOUNT_LEN, FairError::InvalidParameter);
    let mut mint = [0u8; 32];
    mint.copy_from_slice(&data[0..32]);
    let mut amt = [0u8; 8];
    amt.copy_from_slice(&data[64..72]);
    Ok((Pubkey::new_from_array(mint), u64::from_le_bytes(amt)))
}

/// Removed after the 2026-12-10 third-round review: computing the constant product from vault balances can be manipulated by transferring tokens into the vault, so the quote floor now reads pool state (utils::damm_pool_min_out). vault_mint_and_amount is kept for other callers that read passthrough accounts.



// ---------------------------------------------------------------- buyback and burn

#[derive(Accounts)]
pub struct BurnBuyback<'info> {
    #[account(mut, seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [TOKEN_CONFIG_SEED, mother_mint.key().as_ref()],
        bump = token_config.bump,
        constraint = token_config.is_mother @ FairError::InvalidParameter
    )]
    pub token_config: Account<'info, TokenConfig>,

    /// CHECK: burn vault (source of SOL)
    #[account(mut, seeds = [BURN_VAULT_SEED], bump, address = config.burn_vault @ FairError::VaultMismatch)]
    pub burn_vault: UncheckedAccount<'info>,

    #[account(mut, address = config.mother_mint @ FairError::MotherMintMissing)]
    pub mother_mint: InterfaceAccount<'info, Mint>,

    /// CHECK: WSOL mint constant
    #[account(address = WSOL_MINT)]
    pub wsol_mint: UncheckedAccount<'info>,

    #[account(
        mut,
        constraint = pair_ata.mint == mother_mint.key() @ FairError::InvalidParameter,
        constraint = pair_ata.owner == config.key() @ FairError::InvalidParameter
    )]
    pub pair_ata: InterfaceAccount<'info, TokenAccount>,

    /// CHECK: this mother token's own WSOL ATA, owned by its token_config, used as the unwrap channel. This used to be the single platform-wide ATA under config, so anyone could pre-fund it and any token claiming pool fees would sweep other tokens' balances on close. Each token now has its own account and nobody can borrow another's channel.


    #[account(mut)]
    pub wsol_ata: UncheckedAccount<'info>,

    #[account(
        seeds = [ALLOWED_DAMM_SEED, damm_program.key().as_ref(), allowed_damm.migration_config.as_ref()],
        bump = allowed_damm.bump
    )]
    pub allowed_damm: Account<'info, AllowedDamm>,

    /// CHECK: external AMM program
    pub damm_program: UncheckedAccount<'info>,
    /// CHECK: pool
    #[account(mut)]
    pub pool: UncheckedAccount<'info>,
    /// CHECK: pool authority
    pub pool_authority: UncheckedAccount<'info>,
    /// CHECK: pool vault a
    #[account(mut)]
    pub token_a_vault: UncheckedAccount<'info>,
    /// CHECK: pool vault b
    #[account(mut)]
    pub token_b_vault: UncheckedAccount<'info>,
    /// CHECK: event authority
    pub event_authority: UncheckedAccount<'info>,

    pub token_a_program: Interface<'info, TokenInterface>,
    pub token_b_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
    /// CHECK: the caller. The WSOL channel deposit must be fronted by a signer owned by the system program, because the ATA program creates accounts through a system transfer and a program PDA as payer is rejected (invalid program argument). Whatever is fronted is returned in full before the instruction ends, so the net is zero.


    #[account(mut)]
    pub payer: Signer<'info>,
}

pub fn burn_buyback(ctx: Context<BurnBuyback>, min_fair_out: u64) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    // Only the buyback operator registered in config (the keeper hot key) may call this. If anyone could, the timing of the next buyback would be predictable and sell orders placed in front would eat our spread. With single-signer execution outsiders cannot see when the buy happens, and the money can still only be spent buying the mother token at market and burning it.


    require_keys_eq!(
        ctx.accounts.payer.key(),
        ctx.accounts.config.ops,
        FairError::Unauthorized
    );
    require!(min_fair_out > 0, FairError::InvalidParameter);

    // Existing tokens keep operating regardless of the whitelist switch: active only gates new registrations (see create and bind), and disabling an old record must not freeze fee claims, buybacks and add-liquidity for tokens already launched. The global emergency stop is paused, controlled by the admin multisig.


    let a = &ctx.accounts.allowed_damm;
    require_keys_eq!(
        ctx.accounts.damm_program.key(),
        a.program,
        FairError::DammNotAllowed
    );
    require!(
        ctx.accounts.pool.key() == ctx.accounts.token_config.pool,
        FairError::PoolNotBound
    );
    // Whichever whitelist record is passed in, the pool must derive from that record's config; the 0.5% fee rate is checked at the same time.
    {
        let pool_owner = *ctx.accounts.pool.owner;
        let data = ctx.accounts.pool.try_borrow_data()?;
        verify_damm_pool(
            a,
            &pool_owner,
            &ctx.accounts.token_config.mint,
            &ctx.accounts.pool.key(),
            &data,
        )?;
    }

    // The WSOL unwrap channel must be this mother token's own ATA, uniquely determined by (token_config, WSOL), so nobody can slip a second account in.

    let tc_key = ctx.accounts.token_config.key();
    let expected_wsol_ata = get_associated_token_address_with_program_id(
        &tc_key,
        &WSOL_MINT,
        ctx.accounts.token_b_program.key,
    );
    require_keys_eq!(
        ctx.accounts.wsol_ata.key(),
        expected_wsol_ata,
        FairError::VaultMismatch
    );

    // Create the channel first, then read the balance: the rent is fronted by the caller because a PDA cannot front it, and on close the rent goes back to the vault and is returned to the caller before the instruction ends, netting to zero.

    let rent_paid = ensure_ata(
        &ctx.accounts.associated_token_program.to_account_info(),
        &ctx.accounts.wsol_ata.to_account_info(),
        &ctx.accounts.token_config.to_account_info(),
        &ctx.accounts.wsol_mint.to_account_info(),
        &ctx.accounts.payer.to_account_info(),
        &ctx.accounts.system_program.to_account_info(),
        &ctx.accounts.token_b_program.to_account_info(),
        &[],
    )?;

    // The vault must never be emptied in one go: a PDA with zero lamports is reaped by the runtime, and the next system transfer would leave it owned by the system program, after which this program can no longer sign for it. A rent-exempt floor of zero bytes is kept. A single call is also capped at 5 SOL: one round finishes in one call and the rest waits in the vault.


    let vault = ctx.accounts.burn_vault.to_account_info();
    let rent_min = Rent::get()?.minimum_balance(0);
    let available = vault.lamports().saturating_sub(rent_min);
    let amount = available.min(BUYBACK_MAX_LAMPORTS);
    require!(amount > 0, FairError::BelowThreshold);

    // 1. SOL → wSOL
    anchor_lang::system_program::transfer(
        CpiContext::new_with_signer(
            ctx.accounts.system_program.to_account_info(),
            anchor_lang::system_program::Transfer {
                from: vault.clone(),
                to: ctx.accounts.wsol_ata.to_account_info(),
            },
            &[&[BURN_VAULT_SEED, &[ctx.bumps.burn_vault]]],
        ),
        amount,
    )?;
    invoke_signed(
        &sync_native_ix(
            ctx.accounts.token_b_program.key(),
            ctx.accounts.wsol_ata.key(),
        ),
        &[ctx.accounts.wsol_ata.to_account_info()],
        &[],
    )?;

    // On-chain slippage floor for buyback (restored on 2026-12-10 with a 10% tolerance). The 2026-12-10 review found that the earlier constant-product floor built on both vault balances was meaningless, since anyone could transfer tokens in; the floor now reads the pool account's own sqrt_price and liquidity (utils::damm_pool_min_out), which donations cannot move. Three constraints still stack: only config.ops may call, at most 5 SOL per call, and the on-chain 10% floor, with a caller-supplied min_fair_out only able to tighten it.





    let min_out = {
        let pool_data = ctx.accounts.pool.try_borrow_data()?;
        damm_pool_min_out(
            &ctx.accounts.allowed_damm,
            &pool_data,
            amount,
            BUYBACK_SLIPPAGE_BPS,
        )?
    }
    .max(min_fair_out);

    // 2. wSOL to mother token, straight into config's mother ATA. The channel account belongs to token_config and DAMM's swap treats the payer as the authority of the input account, so the payer here must be token_config rather than config, and it must actually sign.


    let tc_key = ctx.accounts.token_config.key();
    let mint_key = ctx.accounts.mother_mint.key();
    let tc_seeds: &[&[u8]] = &[TOKEN_CONFIG_SEED, mint_key.as_ref(), &[ctx.accounts.token_config.bump]];
    let before = ctx.accounts.pair_ata.amount;
    invoke_signed(
        &swap_ix(
            a.disc_swap,
            ctx.accounts.damm_program.key(),
            ctx.accounts.pool_authority.key(),
            ctx.accounts.pool.key(),
            ctx.accounts.wsol_ata.key(),
            ctx.accounts.pair_ata.key(),
            ctx.accounts.token_a_vault.key(),
            ctx.accounts.token_b_vault.key(),
            ctx.accounts.mother_mint.key(),
            WSOL_MINT,
            tc_key,
            ctx.accounts.token_a_program.key(),
            ctx.accounts.token_b_program.key(),
            ctx.accounts.event_authority.key(),
            amount,
            min_out,
        ),
        &[
            ctx.accounts.token_config.to_account_info(),
            ctx.accounts.pool_authority.to_account_info(),
            ctx.accounts.pool.to_account_info(),
            ctx.accounts.wsol_ata.to_account_info(),
            ctx.accounts.pair_ata.to_account_info(),
            ctx.accounts.token_a_vault.to_account_info(),
            ctx.accounts.token_b_vault.to_account_info(),
            ctx.accounts.mother_mint.to_account_info(),
            ctx.accounts.wsol_mint.to_account_info(),
            ctx.accounts.token_a_program.to_account_info(),
            ctx.accounts.token_b_program.to_account_info(),
            ctx.accounts.event_authority.to_account_info(),
            ctx.accounts.damm_program.to_account_info(),
        ],
        &[tc_seeds],
    )?;
    ctx.accounts.pair_ata.reload()?;
    let bought = ctx
        .accounts
        .pair_ata
        .amount
        .checked_sub(before)
        .ok_or(FairError::MathOverflow)?;
    require!(bought >= min_out, FairError::BelowThreshold);

    // 3. Real burn: token instruction 8, so the supply really decreases.
    burn_signed(
        &ctx.accounts.token_a_program.to_account_info(),
        &ctx.accounts.pair_ata.to_account_info(),
        &ctx.accounts.mother_mint.to_account_info(),
        &ctx.accounts.config.to_account_info(),
        bought,
        &[&[CONFIG_SEED, &[ctx.accounts.config.bump]]],
    )?;

    // 4. Close the channel: closing returns the remaining rent to burn_vault and leaves no account behind for the next round. The swap moves the full amount in and out, so normally only rent is left; closing also unwraps any dust back into the vault.

    close_account_signed(
        &ctx.accounts.token_b_program.to_account_info(),
        &ctx.accounts.wsol_ata.to_account_info(),
        &ctx.accounts.burn_vault.to_account_info(),
        &ctx.accounts.token_config.to_account_info(),
        &[tc_seeds],
    )?;
    // Return the caller's deposit in full. Closing has already sent that rent back to the vault, so the two movements net to zero. The vault is owned by the system program (created by a plain transfer), so it can only be paid through a system transfer; editing lamports directly is rejected as instruction spent from the balance of an account it does not own.


    let refund = rent_paid.min(ctx.accounts.burn_vault.lamports());
    if refund > 0 {
        anchor_lang::system_program::transfer(
            CpiContext::new_with_signer(
                ctx.accounts.system_program.to_account_info(),
                anchor_lang::system_program::Transfer {
                    from: ctx.accounts.burn_vault.to_account_info(),
                    to: ctx.accounts.payer.to_account_info(),
                },
                &[&[BURN_VAULT_SEED, &[ctx.bumps.burn_vault]]],
            ),
            refund,
        )?;
    }

    emit!(Burned {
        sol_spent: amount,
        fair_burned: bought,
    });
    Ok(())
}

// ---------------------------------------------------------------- automatic add-liquidity

#[derive(Accounts)]
pub struct AddLiquidityVault<'info> {
    #[account(mut, seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [TOKEN_CONFIG_SEED, fair_mint.key().as_ref()],
        bump = token_config.bump,
        constraint = token_config.is_mother @ FairError::InvalidParameter
    )]
    pub token_config: Account<'info, TokenConfig>,

    /// CHECK: liquidity vault (source of SOL)
    #[account(mut, seeds = [LIQ_VAULT_SEED], bump, address = config.liq_vault @ FairError::VaultMismatch)]
    pub liq_vault: UncheckedAccount<'info>,

    #[account(mut, address = config.mother_mint @ FairError::MotherMintMissing)]
    pub fair_mint: InterfaceAccount<'info, Mint>,

    /// CHECK: WSOL mint constant
    #[account(address = WSOL_MINT)]
    pub wsol_mint: UncheckedAccount<'info>,

    /// CHECK: WSOL channel. This instruction requires ATA(config, WSOL), asserted below as expected_wsol_ata: DAMM's add_liquidity accepts a single payer, and both the pair ATA and the position NFT belong to config, so the channel must share config's owner. Only channels that persist across instructions (fee claim, buyback) are isolated per token_config.


    #[account(mut)]
    pub wsol_ata: UncheckedAccount<'info>,

    #[account(
        mut,
        constraint = pair_ata.mint == fair_mint.key() @ FairError::InvalidParameter,
        constraint = pair_ata.owner == config.key() @ FairError::InvalidParameter
    )]
    pub pair_ata: InterfaceAccount<'info, TokenAccount>,

    #[account(
        seeds = [ALLOWED_DAMM_SEED, damm_program.key().as_ref(), allowed_damm.migration_config.as_ref()],
        bump = allowed_damm.bump
    )]
    pub allowed_damm: Account<'info, AllowedDamm>,

    /// CHECK: external AMM program
    pub damm_program: UncheckedAccount<'info>,
    /// CHECK: pool
    #[account(mut)]
    pub pool: UncheckedAccount<'info>,
    /// CHECK: pool authority
    pub pool_authority: UncheckedAccount<'info>,
    /// CHECK: pool vault a
    #[account(mut)]
    pub token_a_vault: UncheckedAccount<'info>,
    /// CHECK: pool vault b
    #[account(mut)]
    pub token_b_vault: UncheckedAccount<'info>,
    /// CHECK: event authority
    pub event_authority: UncheckedAccount<'info>,

    /// CHECK: position
    #[account(mut)]
    pub position: UncheckedAccount<'info>,
    /// CHECK: position NFT account
    #[account(mut)]
    pub position_nft_account: UncheckedAccount<'info>,
    /// CHECK: when a new position is created this must be the freshly minted mint and a signer; when adding to an existing position it is only a placeholder and does not sign.
    #[account(mut)]
    pub position_nft_mint: UncheckedAccount<'info>,
    #[account(mut)]
    pub payer: Signer<'info>,
    /// Add-liquidity operator: must be config.ops. The timing of add-liquidity is itself an attack surface, since a front-running swap changes the pool state the floor depends on, so the trigger cannot be left to an arbitrary payer; the slippage parameters come from this controlled operator too.


    #[account(constraint = operator.key() == config.ops @ FairError::Unauthorized)]
    pub operator: Signer<'info>,

    pub token_a_program: Interface<'info, TokenInterface>,
    pub token_b_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

pub fn add_liquidity_vault(
    ctx: Context<AddLiquidityVault>,
    sol_amount: u64,
    liquidity_delta: u128,
    token_a_max: u64,
    token_b_max: u64,
    min_fair_out: u64,
) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    require!(liquidity_delta > 0, FairError::InvalidParameter);
    require!(min_fair_out > 0, FairError::InvalidParameter);
    // The tier is fixed: exactly 5 SOL per call (2.5 buys FAIR and 2.5 pairs directly), with no range and no intermediate value. The earlier check only required more than 5 SOL, so a caller passing 5.000000001 SOL got through and the one-tier-per-5-SOL vault convention broke; hence an equality check here.


    require!(
        sol_amount == AUTO_EXEC_MIN_LAMPORTS,
        FairError::InvalidParameter
    );
    require!(
        ctx.accounts.liq_vault.lamports() >= sol_amount,
        FairError::InsufficientVaultBalance
    );
    // The vault must hold one full tier plus a little extra before acting, so it is never emptied to exactly zero and reaped.
    require!(
        ctx.accounts.liq_vault.lamports() > AUTO_EXEC_MIN_LAMPORTS,
        FairError::BelowThreshold
    );

    // Existing tokens keep operating regardless of the whitelist switch: active only gates new registrations, and the global stop is paused.
    let a = &ctx.accounts.allowed_damm;
    require_keys_eq!(
        ctx.accounts.damm_program.key(),
        a.program,
        FairError::DammNotAllowed
    );
    require!(
        ctx.accounts.pool.key() == ctx.accounts.token_config.pool,
        FairError::PoolNotBound
    );
    // Whichever whitelist record is passed in, the pool must derive from that record's config; with several records, comparing only active and program would let a wrong record through.

    {
        let pool_owner = *ctx.accounts.pool.owner;
        let data = ctx.accounts.pool.try_borrow_data()?;
        verify_damm_pool(
            a,
            &pool_owner,
            &ctx.accounts.token_config.mint,
            &ctx.accounts.token_config.pool,
            &data,
        )?;
    }

    // WSOL channel: this instruction creates, buys, pairs and closes inside one transaction, so the channel never persists and derives from config. DAMM's add_liquidity takes a single payer and both the pair ATA and the position NFT belong to config, so the channel must share config's owner. Only the fee claim and buyback channels persist and are therefore isolated per token_config.



    let expected_wsol_ata = get_associated_token_address_with_program_id(
        &ctx.accounts.config.key(),
        &WSOL_MINT,
        ctx.accounts.token_b_program.key,
    );
    require_keys_eq!(
        ctx.accounts.wsol_ata.key(),
        expected_wsol_ata,
        FairError::VaultMismatch
    );

    let cfg_seeds: &[&[u8]] = &[CONFIG_SEED, &[ctx.accounts.config.bump]];
    let signer: &[&[&[u8]]] = &[cfg_seeds];

    // Create the channel if it does not exist: the deposit is fronted by the caller because a PDA cannot, and on close that rent returns to the vault and is refunded to the caller before the instruction ends, netting to zero.

    let rent_paid = ensure_ata(
        &ctx.accounts.associated_token_program.to_account_info(),
        &ctx.accounts.wsol_ata.to_account_info(),
        &ctx.accounts.config.to_account_info(),
        &ctx.accounts.wsol_mint.to_account_info(),
        &ctx.accounts.payer.to_account_info(),
        &ctx.accounts.system_program.to_account_info(),
        &ctx.accounts.token_b_program.to_account_info(),
        &[],
    )?;
    // The rent for creating the channel comes out of liq_vault, and the balance must still cover the 5 SOL tier afterwards.
    require!(
        ctx.accounts.liq_vault.lamports() >= sol_amount,
        FairError::InsufficientVaultBalance
    );

    let buy_part = sol_amount / 2;
    let keep_part = sol_amount.saturating_sub(buy_part);
    require!(buy_part > 0 && keep_part > 0, FairError::InvalidParameter);

    // The buy half uses the same floor as buyback (reading the pool's sqrt_price and liquidity), and a caller-supplied min_fair_out can only tighten it. Add-liquidity is not permissionless: the operator must be config.ops and must sign, so the adversary here is a compromised ops hot key and the floor is the hard lower bound against it.



    let min_out = {
        let pool_data = ctx.accounts.pool.try_borrow_data()?;
        damm_pool_min_out(
            &ctx.accounts.allowed_damm,
            &pool_data,
            buy_part,
            MAX_SLIPPAGE_BPS,
        )?
    }
    .max(min_fair_out);
    require!(min_out > 0, FairError::InvalidParameter);

    // 1. Buy half: SOL to wSOL to mother token.
    anchor_lang::system_program::transfer(
        CpiContext::new_with_signer(
            ctx.accounts.system_program.to_account_info(),
            anchor_lang::system_program::Transfer {
                from: ctx.accounts.liq_vault.to_account_info(),
                to: ctx.accounts.wsol_ata.to_account_info(),
            },
            &[&[LIQ_VAULT_SEED, &[ctx.bumps.liq_vault]]],
        ),
        buy_part,
    )?;
    invoke_signed(
        &sync_native_ix(
            ctx.accounts.token_b_program.key(),
            ctx.accounts.wsol_ata.key(),
        ),
        &[ctx.accounts.wsol_ata.to_account_info()],
        &[],
    )?;

    let before = ctx.accounts.pair_ata.amount;
    invoke_signed(
        &swap_ix(
            a.disc_swap,
            ctx.accounts.damm_program.key(),
            ctx.accounts.pool_authority.key(),
            ctx.accounts.pool.key(),
            ctx.accounts.wsol_ata.key(),
            ctx.accounts.pair_ata.key(),
            ctx.accounts.token_a_vault.key(),
            ctx.accounts.token_b_vault.key(),
            ctx.accounts.fair_mint.key(),
            WSOL_MINT,
            ctx.accounts.config.key(),
            ctx.accounts.token_a_program.key(),
            ctx.accounts.token_b_program.key(),
            ctx.accounts.event_authority.key(),
            buy_part,
            min_out,
        ),
        &[
            ctx.accounts.config.to_account_info(),
            ctx.accounts.pool_authority.to_account_info(),
            ctx.accounts.pool.to_account_info(),
            ctx.accounts.wsol_ata.to_account_info(),
            ctx.accounts.pair_ata.to_account_info(),
            ctx.accounts.token_a_vault.to_account_info(),
            ctx.accounts.token_b_vault.to_account_info(),
            ctx.accounts.fair_mint.to_account_info(),
            ctx.accounts.wsol_mint.to_account_info(),
            ctx.accounts.token_a_program.to_account_info(),
            ctx.accounts.token_b_program.to_account_info(),
            ctx.accounts.event_authority.to_account_info(),
            ctx.accounts.damm_program.to_account_info(),
        ],
        &[cfg_seeds],
    )?;
    ctx.accounts.pair_ata.reload()?;
    let bought = ctx
        .accounts
        .pair_ata
        .amount
        .checked_sub(before)
        .ok_or(FairError::MathOverflow)?;
    require!(bought >= min_out, FairError::InvalidParameter);

    // 2. Park half: SOL to wSOL, left in the account for pairing.
    anchor_lang::system_program::transfer(
        CpiContext::new_with_signer(
            ctx.accounts.system_program.to_account_info(),
            anchor_lang::system_program::Transfer {
                from: ctx.accounts.liq_vault.to_account_info(),
                to: ctx.accounts.wsol_ata.to_account_info(),
            },
            &[&[LIQ_VAULT_SEED, &[ctx.bumps.liq_vault]]],
        ),
        keep_part,
    )?;
    invoke_signed(
        &sync_native_ix(
            ctx.accounts.token_b_program.key(),
            ctx.accounts.wsol_ata.key(),
        ),
        &[ctx.accounts.wsol_ata.to_account_info()],
        &[],
    )?;

    // 3. Add liquidity and lock it permanently. The position is always the one recorded by bind_pool, which stores pool, position and position_nft in one go, and this instruction requires token_config.pool to be set, so the create-a-new-position branch could never run (it was dead code and has been deleted, which also removed the requirement that position_nft_mint sign and closed one exploitable entry).




    require_keys_eq!(
        ctx.accounts.position.key(),
        ctx.accounts.token_config.position,
        FairError::InvalidPosition
    );
    require_keys_eq!(
        ctx.accounts.position_nft_mint.key(),
        ctx.accounts.token_config.position_nft,
        FairError::InvalidPosition
    );

    // Starting point of the pairing ledger: how much wSOL is actually reserved for pairing in this tier, including balances others pre-sent, so the amount used is computed as a difference and pre-funding cannot skew it.

    let (_pair_mint, pair_before) = vault_mint_and_amount(&ctx.accounts.wsol_ata)?;

    let mut data = Vec::with_capacity(8 + 16 + 8 + 8);
    data.extend_from_slice(&ctx.accounts.allowed_damm.disc_add_liquidity);
    data.extend_from_slice(&liquidity_delta.to_le_bytes());
    data.extend_from_slice(&token_a_max.to_le_bytes());
    data.extend_from_slice(&token_b_max.to_le_bytes());
    invoke_signed(
        &rix(
            ctx.accounts.damm_program.key(),
            data,
            vec![
                AccountMeta::new(ctx.accounts.pool.key(), false),
                AccountMeta::new(ctx.accounts.position.key(), false),
                AccountMeta::new(ctx.accounts.pair_ata.key(), false),
                AccountMeta::new(ctx.accounts.wsol_ata.key(), false),
                AccountMeta::new(ctx.accounts.token_a_vault.key(), false),
                AccountMeta::new(ctx.accounts.token_b_vault.key(), false),
                AccountMeta::new_readonly(ctx.accounts.fair_mint.key(), false),
                AccountMeta::new_readonly(WSOL_MINT, false),
                AccountMeta::new_readonly(ctx.accounts.position_nft_account.key(), false),
                AccountMeta::new_readonly(ctx.accounts.config.key(), true),
                AccountMeta::new_readonly(ctx.accounts.token_a_program.key(), false),
                AccountMeta::new_readonly(ctx.accounts.token_b_program.key(), false),
                AccountMeta::new_readonly(ctx.accounts.event_authority.key(), false),
                AccountMeta::new_readonly(ctx.accounts.damm_program.key(), false),
            ],
        ),
        &[
            ctx.accounts.config.to_account_info(),
            ctx.accounts.pool.to_account_info(),
            ctx.accounts.position.to_account_info(),
            ctx.accounts.pair_ata.to_account_info(),
            ctx.accounts.wsol_ata.to_account_info(),
            ctx.accounts.token_a_vault.to_account_info(),
            ctx.accounts.token_b_vault.to_account_info(),
            ctx.accounts.fair_mint.to_account_info(),
            ctx.accounts.wsol_mint.to_account_info(),
            ctx.accounts.position_nft_account.to_account_info(),
            ctx.accounts.token_a_program.to_account_info(),
            ctx.accounts.token_b_program.to_account_info(),
            ctx.accounts.event_authority.to_account_info(),
            ctx.accounts.damm_program.to_account_info(),
        ],
        signer,
    )?;

    // Pairing side: upper and lower bounds are checked together (the lower bound was added on 2026-12-10 with a 90% threshold). Upper bound: wSOL spent may not exceed the pairing budget for this tier, and the unused part returns to liq_vault in step 4. Lower bound: at least 90% of the pairing budget must actually be spent, otherwise it is buy-without-pairing, and a call with delta = 1 would still take 2.5 SOL of the buy while the FAIR bought sits in config's ATA waiting for the next tier, which would falsify the whitepaper claim that no bought-but-unpaired state exists on-chain. The threshold is 90% rather than 95% because the keeper quotes 97% of the budget, leaving room after pool fees and rounding plus the 3% quote tolerance, and 90% already rejects tiny deltas. The earlier 6041 regression was a test case whose delta did not match the 5 SOL tier, not a floor failure: the buy-side floor has always applied and passed.








    {
        let (_pair_mint, pair_after) = vault_mint_and_amount(&ctx.accounts.wsol_ata)?;
        let used_pair = pair_before
            .checked_sub(pair_after)
            .ok_or(FairError::MathOverflow)?;
        require!(used_pair <= keep_part, FairError::InvalidParameter);
        require!(
            used_pair
                .checked_mul(BPS_DENOM)
                .ok_or(FairError::MathOverflow)?
                >= keep_part
                    .checked_mul(MIN_PAIR_USED_BPS)
                    .ok_or(FairError::MathOverflow)?,
            FairError::BelowThreshold
        );
    }

    // Pairing side for the token itself: the same convention, counting only the FAIR bought in this call. Earlier only the wSOL side was checked, so FAIR that was bought but not paired stayed as a token_config ATA balance into the next tier (the local regression measured 496.357702646 FAIR left behind while the wSOL side was fully used), which falsified the whitepaper claim on the FAIR side. Both sides now require 90%: unused FAIR means rejection, unused wSOL is returned to the vault in step 4.




    {
        ctx.accounts.pair_ata.reload()?;
        let fair_after = ctx.accounts.pair_ata.amount;
        let fair_before = before.checked_add(bought).ok_or(FairError::MathOverflow)?;
        let used_fair = fair_before
            .checked_sub(fair_after)
            .ok_or(FairError::MathOverflow)?;
        require!(used_fair <= bought, FairError::InvalidParameter);
        require!(
            used_fair
                .checked_mul(BPS_DENOM)
                .ok_or(FairError::MathOverflow)?
                >= bought
                    .checked_mul(MIN_PAIR_USED_BPS)
                    .ok_or(FairError::MathOverflow)?,
            FairError::BelowThreshold
        );
    }

    // Permanent lock: every add-liquidity locks the new portion, so the liquidity the liq_vault contributes never returns to anyone (the position and NFT were recorded by bind_pool and are not rewritten here).

    {
        let mut data = Vec::with_capacity(8 + 16);
        data.extend_from_slice(&ctx.accounts.allowed_damm.disc_permanent_lock);
        data.extend_from_slice(&liquidity_delta.to_le_bytes());
        invoke_signed(
            &rix(
                ctx.accounts.damm_program.key(),
                data,
                vec![
                    AccountMeta::new(ctx.accounts.pool.key(), false),
                    AccountMeta::new(ctx.accounts.position.key(), false),
                    AccountMeta::new_readonly(ctx.accounts.position_nft_account.key(), false),
                    AccountMeta::new_readonly(ctx.accounts.config.key(), true),
                    AccountMeta::new_readonly(ctx.accounts.event_authority.key(), false),
                    AccountMeta::new_readonly(ctx.accounts.damm_program.key(), false),
                ],
            ),
            &[
                ctx.accounts.config.to_account_info(),
                ctx.accounts.pool.to_account_info(),
                ctx.accounts.position.to_account_info(),
                ctx.accounts.position_nft_account.to_account_info(),
                ctx.accounts.event_authority.to_account_info(),
                ctx.accounts.damm_program.to_account_info(),
            ],
            signer,
        )?;
    }

    // 4. Close the channel: the unused wSOL pairing budget and the rent go back to liq_vault together. The channel belongs to config, created and closed inside this instruction, and closing is signed by config as well.

    close_account_signed(
        &ctx.accounts.token_b_program.to_account_info(),
        &ctx.accounts.wsol_ata.to_account_info(),
        &ctx.accounts.liq_vault.to_account_info(),
        &ctx.accounts.config.to_account_info(),
        &[cfg_seeds],
    )?;
    // Refund the deposit to the caller. Closing has already returned that rent to the vault, so the two movements net to zero. The vault belongs to the system program, so only a system transfer works and lamports cannot be edited directly.

    let refund = rent_paid.min(ctx.accounts.liq_vault.lamports());
    if refund > 0 {
        anchor_lang::system_program::transfer(
            CpiContext::new_with_signer(
                ctx.accounts.system_program.to_account_info(),
                anchor_lang::system_program::Transfer {
                    from: ctx.accounts.liq_vault.to_account_info(),
                    to: ctx.accounts.payer.to_account_info(),
                },
                &[&[LIQ_VAULT_SEED, &[ctx.bumps.liq_vault]]],
            ),
            refund,
        )?;
    }

    emit!(LiquidityAdded {
        mint: ctx.accounts.fair_mint.key(),
        sol_amount,
        fair_bought: bought,
        liquidity: liquidity_delta,
    });
    Ok(())
}

// ---------------------------------------------------------------- pool fee claim

#[derive(Accounts)]
pub struct ClaimPoolFee<'info> {
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [TOKEN_CONFIG_SEED, fair_mint.key().as_ref()],
        bump = token_config.bump,
        constraint = token_config.pool != Pubkey::default() @ FairError::PoolNotBound
    )]
    pub token_config: Account<'info, TokenConfig>,

    #[account(mut, address = token_config.mint @ FairError::InvalidParameter)]
    pub fair_mint: InterfaceAccount<'info, Mint>,

    /// CHECK: WSOL mint constant
    #[account(address = WSOL_MINT)]
    pub wsol_mint: UncheckedAccount<'info>,

    /// CHECK: this token's own WSOL ATA, owned by its token_config and uniquely determined by (token_config, WSOL). The old convention shared the single ATA under config, so closing while claiming fees swept other tokens' leftover add-liquidity WSOL into the claiming token's TokenConfig and split 85% of it to the creator. Each token now has its own account and cannot reach another's money.


    #[account(mut)]
    pub wsol_ata: UncheckedAccount<'info>,

    /// Beneficiary ATA on the token side, owned by the position NFT holder: config for the mother and the token's own token_config for a child. This matches bind_pool hardening 2 and the creator convention in fees.rs, and all three must use the same owner, otherwise DAMM's ClaimPositionFee fails with InvalidAuthority (6053, measured locally). The instruction serves both mother and children, since any token can migrate to DAMM, so the owner must be branched rather than hardcoded to config.



    #[account(
        mut,
        constraint = pair_ata.mint == fair_mint.key() @ FairError::InvalidParameter,
        constraint = pair_ata.owner ==
            if token_config.is_mother { config.key() } else { token_config.key() }
            @ FairError::InvalidParameter
    )]
    pub pair_ata: InterfaceAccount<'info, TokenAccount>,

    #[account(
        seeds = [ALLOWED_DAMM_SEED, damm_program.key().as_ref(), allowed_damm.migration_config.as_ref()],
        bump = allowed_damm.bump
    )]
    pub allowed_damm: Account<'info, AllowedDamm>,

    /// CHECK: external AMM program
    pub damm_program: UncheckedAccount<'info>,
    /// CHECK: pool
    pub pool: UncheckedAccount<'info>,
    /// CHECK: pool authority
    pub pool_authority: UncheckedAccount<'info>,
    /// CHECK: pool vault a
    #[account(mut)]
    pub token_a_vault: UncheckedAccount<'info>,
    /// CHECK: pool vault b
    #[account(mut)]
    pub token_b_vault: UncheckedAccount<'info>,
    /// CHECK: position
    #[account(mut, address = token_config.position @ FairError::PoolNotBound)]
    pub position: UncheckedAccount<'info>,
    /// CHECK: position NFT account
    pub position_nft_account: UncheckedAccount<'info>,
    /// CHECK: event authority
    pub event_authority: UncheckedAccount<'info>,

    pub token_a_program: Interface<'info, TokenInterface>,
    pub token_b_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
    /// CHECK: the caller. The WSOL channel deposit must be fronted by a signer owned by the system program, since a PDA as payer is rejected by the ATA program's system create_account; the amount is refunded before the instruction ends, netting to zero.

    #[account(mut)]
    pub payer: Signer<'info>,
}

pub fn claim_pool_fee(ctx: Context<ClaimPoolFee>) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    // The pool must be the one this token bound itself to. The external AMM would also check it through the position, but the binding should be enforced here first: claiming fees against another pool should not get as far as the CPI.

    require_keys_eq!(
        ctx.accounts.pool.key(),
        ctx.accounts.token_config.pool,
        FairError::PoolNotBound
    );

    let a = &ctx.accounts.allowed_damm;
    // Existing tokens keep operating regardless of the whitelist switch: active only gates new registrations, and the global stop is paused.
    require_keys_eq!(
        ctx.accounts.damm_program.key(),
        a.program,
        FairError::DammNotAllowed
    );
    // Whichever whitelist record is passed in, the pool must derive from that record's config; the same rule is shared by bind, buyback and add-liquidity, so a wrong config always fails here.

    {
        let pool_owner = *ctx.accounts.pool.owner;
        let data = ctx.accounts.pool.try_borrow_data()?;
        verify_damm_pool(
            a,
            &pool_owner,
            &ctx.accounts.token_config.mint,
            &ctx.accounts.token_config.pool,
            &data,
        )?;
    }

    // WSOL channel: must be this token's own ATA, uniquely determined by (token_config, WSOL), and no longer borrows the single platform-wide account under config.

    let tc_key = ctx.accounts.token_config.key();
    let expected_wsol_ata = get_associated_token_address_with_program_id(
        &tc_key,
        &WSOL_MINT,
        ctx.accounts.token_b_program.key,
    );
    require_keys_eq!(
        ctx.accounts.wsol_ata.key(),
        expected_wsol_ata,
        FairError::VaultMismatch
    );
    // Create the channel if it does not exist: the caller fronts the deposit, on close the fee plus that rent lands in token_config, and the rent portion is refunded to the caller before the instruction ends, so token_config's net increase is exactly this claim.

    let before = ctx.accounts.token_config.to_account_info().lamports();
    let rent_paid = ensure_ata(
        &ctx.accounts.associated_token_program.to_account_info(),
        &ctx.accounts.wsol_ata.to_account_info(),
        &ctx.accounts.token_config.to_account_info(),
        &ctx.accounts.wsol_mint.to_account_info(),
        &ctx.accounts.payer.to_account_info(),
        &ctx.accounts.system_program.to_account_info(),
        &ctx.accounts.token_b_program.to_account_info(),
        &[],
    )?;
    let tc_bump_arr = [ctx.accounts.token_config.bump];
    let fair_key = ctx.accounts.fair_mint.key();
    let tc_seeds: &[&[u8]] = &[TOKEN_CONFIG_SEED, fair_key.as_ref(), &tc_bump_arr];
    let cfg_seeds: &[&[u8]] = &[CONFIG_SEED, &[ctx.accounts.config.bump]];

    // The owner of this CPI must be the position NFT holder, since DAMM only accepts its signature: for the mother, step 5 of pool creation transferred the creator to config and the NFT sits under config; for a child, the creator is the token's own token_config (curve fees also require its signature) and the NFT sits under token_config. This matches bind_pool hardening 2 and claim_curve_fees in fees.rs, and all three must use the same owner convention.



    let is_mother = ctx.accounts.token_config.is_mother;
    let owner_info = if is_mother {
        ctx.accounts.config.to_account_info()
    } else {
        ctx.accounts.token_config.to_account_info()
    };
    let owner_key = owner_info.key();
    let signer_groups: [&[&[u8]]; 1] = if is_mother { [cfg_seeds] } else { [tc_seeds] };

    let mut data = Vec::with_capacity(8);
    data.extend_from_slice(&ctx.accounts.allowed_damm.disc_claim_fee);
    invoke_signed(
        &rix(
            ctx.accounts.damm_program.key(),
            data,
            vec![
                AccountMeta::new_readonly(ctx.accounts.pool_authority.key(), false),
                AccountMeta::new_readonly(ctx.accounts.pool.key(), false),
                AccountMeta::new(ctx.accounts.position.key(), false),
                AccountMeta::new(ctx.accounts.pair_ata.key(), false),
                AccountMeta::new(ctx.accounts.wsol_ata.key(), false),
                AccountMeta::new(ctx.accounts.token_a_vault.key(), false),
                AccountMeta::new(ctx.accounts.token_b_vault.key(), false),
                AccountMeta::new_readonly(ctx.accounts.fair_mint.key(), false),
                AccountMeta::new_readonly(WSOL_MINT, false),
                AccountMeta::new_readonly(ctx.accounts.position_nft_account.key(), false),
                AccountMeta::new_readonly(owner_key, true),
                AccountMeta::new_readonly(ctx.accounts.token_a_program.key(), false),
                AccountMeta::new_readonly(ctx.accounts.token_b_program.key(), false),
                AccountMeta::new_readonly(ctx.accounts.event_authority.key(), false),
                AccountMeta::new_readonly(ctx.accounts.damm_program.key(), false),
            ],
        ),
        &[
            owner_info.clone(),
            ctx.accounts.pool_authority.to_account_info(),
            ctx.accounts.pool.to_account_info(),
            ctx.accounts.position.to_account_info(),
            ctx.accounts.pair_ata.to_account_info(),
            ctx.accounts.wsol_ata.to_account_info(),
            ctx.accounts.token_a_vault.to_account_info(),
            ctx.accounts.token_b_vault.to_account_info(),
            ctx.accounts.fair_mint.to_account_info(),
            ctx.accounts.wsol_mint.to_account_info(),
            ctx.accounts.position_nft_account.to_account_info(),
            ctx.accounts.token_a_program.to_account_info(),
            ctx.accounts.token_b_program.to_account_info(),
            ctx.accounts.event_authority.to_account_info(),
            ctx.accounts.damm_program.to_account_info(),
        ],
        &signer_groups,
    )?;

    // Unwrap wSOL: close this token's own ATA and return the claimed fee plus the fronted rent to token_config. The rent originally came from token_config, so its net increase is exactly this claim; split_*_fees then distributes 4/3/2/1 or 85/10/5, and the money never rests in anyone's private key.


    close_account_signed(
        &ctx.accounts.token_b_program.to_account_info(),
        &ctx.accounts.wsol_ata.to_account_info(),
        &ctx.accounts.token_config.to_account_info(),
        &ctx.accounts.token_config.to_account_info(),
        &[tc_seeds],
    )?;
    // Refund the deposit to the caller: token_config's net increase is the claim plus the deposit, so subtracting the deposit leaves the real fee.
    let gross = ctx
        .accounts
        .token_config
        .to_account_info()
        .lamports()
        .saturating_sub(before);
    let refund = rent_paid.min(gross);
    if refund > 0 {
        move_lamports(
            &ctx.accounts.token_config.to_account_info(),
            &ctx.accounts.payer.to_account_info(),
            refund,
        )?;
    }

    emit!(PoolFeeClaimed {
        mint: ctx.accounts.fair_mint.key(),
    });
    Ok(())
}

#[event]
pub struct Burned {
    pub sol_spent: u64,
    pub fair_burned: u64,
}

#[event]
pub struct LiquidityAdded {
    pub mint: Pubkey,
    pub sol_amount: u64,
    pub fair_bought: u64,
    pub liquidity: u128,
}

#[event]
pub struct PoolFeeClaimed {
    pub mint: Pubkey,
}
