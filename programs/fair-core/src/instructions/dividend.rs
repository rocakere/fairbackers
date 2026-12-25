use anchor_lang::prelude::*;
use anchor_lang::solana_program::keccak;

use crate::constants::*;
use crate::errors::FairError;
use crate::state::{Config, DividendClaim, DividendRound};
use crate::utils::move_lamports;

/// Leaf: keccak256(0x00 || claimant || amount_le)
pub fn leaf_hash(claimant: &Pubkey, amount: u64) -> [u8; 32] {
    let mut buf = [0u8; 41];
    buf[0] = 0;
    buf[1..33].copy_from_slice(claimant.as_ref());
    buf[33..41].copy_from_slice(&amount.to_le_bytes());
    keccak::hashv(&[&buf]).0
}

/// Node: keccak256(0x01 || min || max), sorted before concatenation to prevent second-preimage attacks.
pub fn node_hash(a: [u8; 32], b: [u8; 32]) -> [u8; 32] {
    let (x, y) = if a <= b { (a, b) } else { (b, a) };
    keccak::hashv(&[&[1u8], &x, &y]).0
}

pub fn verify_proof(
    root: [u8; 32],
    claimant: &Pubkey,
    amount: u64,
    proof: &[[u8; 32]],
) -> bool {
    if proof.len() > MAX_PROOF_LEN {
        return false;
    }
    let mut h = leaf_hash(claimant, amount);
    for p in proof {
        h = node_hash(h, *p);
    }
    h == root
}

#[derive(Accounts)]
#[instruction(round_id: u64, root: [u8; 32], total: u64, snapshot_slot: u64)]
pub struct CreateDividendRound<'info> {
    #[account(mut)]
    pub dividend_authority: Signer<'info>,

    #[account(
        mut,
        seeds = [CONFIG_SEED],
        bump = config.bump,
        constraint = config.dividend_authority == dividend_authority.key() @ FairError::Unauthorized
    )]
    pub config: Account<'info, Config>,

    /// CHECK: dividend vault
    #[account(mut, address = config.dividend_vault @ FairError::VaultMismatch)]
    pub dividend_vault: UncheckedAccount<'info>,

    #[account(
        init,
        payer = dividend_authority,
        space = 8 + DividendRound::INIT_SPACE,
        seeds = [DIVIDEND_ROUND_SEED, &round_id.to_le_bytes()],
        bump
    )]
    pub round: Account<'info, DividendRound>,

    pub system_program: Program<'info, System>,
}

pub fn create_dividend_round(
    ctx: Context<CreateDividendRound>,
    round_id: u64,
    root: [u8; 32],
    total: u64,
    snapshot_slot: u64,
) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    require!(total > 0, FairError::InvalidParameter);
    require!(root != [0u8; 32], FairError::InvalidParameter);
    // Limits follow version 0: no round below 20 SOL, since spreading it over every address would not even cover rent, and at most 200 SOL per round.
    require!(total >= DIVIDEND_MIN_LAMPORTS, FairError::BelowThreshold);
    require!(total <= DIVIDEND_MAX_LAMPORTS, FairError::AmountTooLarge);

    // The vault holds a single pot. A round's amount must stack on top of what earlier rounds committed and have not yet paid out: checking only that vault.lamports() >= total would let a 200 SOL vault open ten rounds of 200 SOL each and pass them all, promising 2000 while only 200 can ever be paid. Version 0 used the single outstanding field in config and this copies it: add on opening, subtract on claim, and return the unclaimed part on closing.



    let promised = ctx
        .accounts
        .config
        .dividend_outstanding
        .checked_add(total)
        .ok_or(FairError::AmountTooLarge)?;
    let vault = ctx.accounts.dividend_vault.to_account_info();
    require!(
        vault.lamports() >= promised,
        FairError::InsufficientVaultBalance
    );

    // Money is no longer pre-transferred into round: round is a PDA owned by this program that carries data, and a system transfer destination must have no data, so the transfer cannot land. Instead opening a round only records the books and claims are paid straight from the vault, with total_lamports locking each round's amount so the same money cannot be allocated twice.


    let (vault_key, _) = Pubkey::find_program_address(&[DIVIDEND_VAULT_SEED], &crate::ID);
    require_keys_eq!(vault_key, ctx.accounts.dividend_vault.key(), FairError::VaultMismatch);

    let r = &mut ctx.accounts.round;
    r.id = round_id;
    r.root = root;
    r.total_lamports = total;
    r.claimed_lamports = 0;
    r.snapshot_slot = snapshot_slot;
    r.created_at = Clock::get()?.unix_timestamp;
    r.closed = false;
    r.bump = ctx.bumps.round;

    ctx.accounts.config.dividend_outstanding = promised;

    emit!(RoundCreated {
        round_id,
        total,
        root,
        snapshot_slot,
    });
    Ok(())
}

#[derive(Accounts)]
#[instruction(round_id: u64, amount: u64)]
pub struct ClaimDividend<'info> {
    #[account(mut)]
    pub claimant: Signer<'info>,

    /// The emergency stop must cover claiming: nothing can be claimed while paused.
    #[account(mut, seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [DIVIDEND_ROUND_SEED, &round_id.to_le_bytes()],
        bump = round.bump,
        constraint = !round.closed @ FairError::RoundClosed
    )]
    pub round: Account<'info, DividendRound>,

    /// Claim record.
    ///
    /// init_if_needed is used instead of init: with init the second claim would be rejected by Anchor as account already in use (custom 0) and negative tests could only pass on that unrelated error, so the real AlreadyClaimed(6036) would never appear. With init_if_needed the first line below decides explicitly that the claim already happened and the error is 6036.



    #[account(
        init_if_needed,
        payer = claimant,
        space = 8 + DividendClaim::INIT_SPACE,
        seeds = [DIVIDEND_CLAIM_SEED, &round_id.to_le_bytes(), claimant.key().as_ref()],
        bump
    )]
    pub claim_record: Account<'info, DividendClaim>,

    /// CHECK: dividend vault (a System-owned PDA with zero data), from which the system program pays the claimant using its signature
    #[account(mut)]
    pub dividend_vault: UncheckedAccount<'info>,

    pub system_program: Program<'info, System>,
}

pub fn claim_dividend(
    ctx: Context<ClaimDividend>,
    round_id: u64,
    amount: u64,
    proof: Vec<[u8; 32]>,
) -> Result<()> {
    let round = &ctx.accounts.round;
    require!(!ctx.accounts.config.paused, FairError::Paused);
    // A claim record with amount > 0 means this round was already claimed, since a record created by init_if_needed starts at zero. This check runs before the proof verification so a repeat claim fails consistently as AlreadyClaimed.

    require!(ctx.accounts.claim_record.amount == 0, FairError::AlreadyClaimed);
    require!(amount > 0, FairError::InvalidParameter);
    require!(
        round.claimed_lamports.saturating_add(amount) <= round.total_lamports,
        FairError::RoundOverClaimed
    );
    require!(
        verify_proof(round.root, &ctx.accounts.claimant.key(), amount, &proof),
        FairError::InvalidProof
    );

    // The money is in the vault, not in this round's account: first confirm the vault balance covers what this round still owes.
    let (vault_key, vault_bump) = Pubkey::find_program_address(&[DIVIDEND_VAULT_SEED], &crate::ID);
    require_keys_eq!(vault_key, ctx.accounts.dividend_vault.key(), FairError::VaultMismatch);
    let remaining = round.total_lamports.saturating_sub(round.claimed_lamports);
    require!(amount <= remaining, FairError::AmountTooLarge);
    let vault_info = ctx.accounts.dividend_vault.to_account_info();
    require!(
        vault_info.lamports() >= amount,
        FairError::InsufficientVaultBalance
    );

    // The vault is a System-owned PDA with zero data, so only a system transfer signed by it works, and the claimant wallet has no data and is a legal destination.

    let seeds: &[&[u8]] = &[DIVIDEND_VAULT_SEED, &[vault_bump]];
    anchor_lang::solana_program::program::invoke_signed(
        &anchor_lang::solana_program::system_instruction::transfer(
            &vault_key,
            &ctx.accounts.claimant.key(),
            amount,
        ),
        &[
            vault_info.clone(),
            ctx.accounts.claimant.to_account_info(),
            ctx.accounts.system_program.to_account_info(),
        ],
        &[seeds],
    )?;

    let rec = &mut ctx.accounts.claim_record;
    rec.round_id = round_id;
    rec.claimant = ctx.accounts.claimant.key();
    rec.amount = amount;
    rec.bump = ctx.bumps.claim_record;

    let round = &mut ctx.accounts.round;
    round.claimed_lamports = round.claimed_lamports.saturating_add(amount);
    // This entry moves from committed to paid. checked as above: going negative means the books are broken and must not be silently clamped to zero.
    ctx.accounts.config.dividend_outstanding = ctx
        .accounts
        .config
        .dividend_outstanding
        .checked_sub(amount)
        .ok_or(FairError::MathOverflow)?;

    emit!(DividendClaimed {
        round_id,
        claimant: rec.claimant,
        amount,
    });
    Ok(())
}

#[derive(Accounts)]
#[instruction(round_id: u64)]
pub struct CloseRound<'info> {
    #[account(mut)]
    pub dividend_authority: Signer<'info>,

    #[account(
        mut,
        seeds = [CONFIG_SEED],
        bump = config.bump,
        constraint = config.dividend_authority == dividend_authority.key() @ FairError::Unauthorized
    )]
    pub config: Account<'info, Config>,

    /// CHECK: dividend vault
    #[account(mut, address = config.dividend_vault @ FairError::VaultMismatch)]
    pub dividend_vault: UncheckedAccount<'info>,

    #[account(
        mut,
        seeds = [DIVIDEND_ROUND_SEED, &round_id.to_le_bytes()],
        bump = round.bump,
        // Closing is allowed once only: outstanding is reduced by the unclaimed part, so a second close would drive the books negative.
        constraint = !round.closed @ FairError::RoundClosed
    )]
    pub round: Account<'info, DividendRound>,
}

/// Close a round: the money never left the vault, so this step does not move vault funds but seals the round. Once closed is set nothing can be claimed (the !round.closed constraint), and any surplus rent still held by the round account goes back to the vault. The name close_round is kept to avoid an ABI change; the semantics are seal the round and return the surplus, not destroy the round account, since historical rounds must stay readable for the front end and for audits.



pub fn close_round(ctx: Context<CloseRound>, _round_id: u64) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    let round_info = ctx.accounts.round.to_account_info();
    let rent = Rent::get()?.minimum_balance(round_info.data_len());
    let refund = round_info.lamports().saturating_sub(rent);
    let unclaimed = ctx
        .accounts
        .round
        .total_lamports
        .saturating_sub(ctx.accounts.round.claimed_lamports);
    if refund > 0 {
        move_lamports(
            &round_info,
            &ctx.accounts.dividend_vault.to_account_info(),
            refund,
        )?;
    }

    ctx.accounts.round.closed = true;
    // The unclaimed part is withdrawn from committed and the money in the vault becomes available balance again. Note this is not a refund: the money never left the vault, only the commitment is void. The event records the two separately, otherwise an auditor would take refunded as money that actually moved.


    //
    // Subtraction uses checked rather than saturating: every unit on this ledger is added when a round opens, subtracted on claim and returned on close, so any negative result means the earlier reconciliation is broken, and clamping to zero would swallow both a double subtraction and a double claim, leaving only the balance to reconstruct from later.


    ctx.accounts.config.dividend_outstanding = ctx
        .accounts
        .config
        .dividend_outstanding
        .checked_sub(unclaimed)
        .ok_or(FairError::MathOverflow)?;
    emit!(RoundClosed {
        round_id: ctx.accounts.round.id,
        refunded: refund,
        unclaimed_released: unclaimed,
    });
    Ok(())
}

#[event]
pub struct RoundCreated {
    pub round_id: u64,
    pub total: u64,
    pub root: [u8; 32],
    pub snapshot_slot: u64,
}

#[event]
pub struct DividendClaimed {
    pub round_id: u64,
    pub claimant: Pubkey,
    pub amount: u64,
}

#[event]
pub struct RoundClosed {
    pub round_id: u64,
    /// Lamports actually moved from the round account back to the vault, which can only be surplus rent.
    pub refunded: u64,
    /// Unclaimed amount voided: the money never moved out of the vault, only this commitment was withdrawn.
    pub unclaimed_released: u64,
}
