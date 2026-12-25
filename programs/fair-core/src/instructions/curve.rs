use anchor_lang::prelude::*;
use anchor_spl::token_interface::{Mint, TokenInterface};

use crate::constants::*;
use crate::errors::FairError;
use crate::state::{AllowedCurve, AllowedDamm, Config, TokenConfig};
use crate::utils::{pubkey_at, u128_at, u64_at, verify_damm_config_guarded, verify_damm_pool};

/// Curve pool shape check shared by registration and migration, so nothing is validated one way at registration and another at runtime. Every offset comes from the whitelist row and allow_curve forces each to be non-zero, so there is no skip-this-check switch. Mother and child currently share the shape, since both pools hold 1,000,000,000 at creation; _is_mother is kept for a future fork.


pub fn verify_curve_pool(
    a: &AllowedCurve,
    dbc_config_key: &Pubkey,
    cfg_data: &[u8],
    pool_key: &Pubkey,
    pool_data: &[u8],
    mint: &Pubkey,
    _is_mother: bool,
) -> Result<()> {
    // Economic parameters are not re-compared here. allow_curve already wrote the constants into the row at creation and compared them against the real fee in the target config, and since only this program can write the AllowedCurve PDA, comparing constants with constants again at runtime would just be circular.



    // 1. The pool must hang under this table rather than some other config.
    require_keys_eq!(
        pubkey_at(pool_data, a.pool_config_off as usize)?,
        *dbc_config_key,
        FairError::DbcConfigMismatch
    );

    // 2. The pool's base mint must be this token.
    require!(a.pool_base_mint_off >= 8, FairError::InvalidParameter);
    require_keys_eq!(
        pubkey_at(pool_data, a.pool_base_mint_off as usize)?,
        *mint,
        FairError::CurveShapeMismatch
    );

    // 3. The pool address must derive from (seed, config, the two mints in order), since the address speaks for itself. DBC builds pools without sorting, so on-chain the order is always [seed, config, baseMint, WSOL]; sort_desc is a table-level field while the base mint differs per token, so both orders are tried and either match passes. sort_desc is kept only for ABI compatibility and no longer decides the outcome.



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

    // 4. Table conventions: migration threshold 400 SOL and total supply 1,000,000,000, both mandatory since the offsets are forced non-zero.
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

    // 5. At creation the pool must hold the full 1,000,000,000. The curve program mints preMigrationTokenSupply (1e15) into the base vault and counts all of it in base_reserve, and the 5% mother reserve sits there too, unreachable by the curve mathematics because the curve only sells 650,000,000. The split happens at migration: 300,000,000 go into DAMM permanent lock and 50,000,000 stay as leftover for withdraw_leftover. Only an upper bound is checked here, greater than zero and at most the total supply, because the pool address is already a hard PDA anchor from step 3 and a strict equality would open a fatal window: pool creation, creator transfer and registration are three separate transactions, so any buy inserted in between would make the pool permanently unregisterable and stall the launch.






    {
        let base_reserve = u64_at(pool_data, a.pool_base_reserve_off as usize)?;
        require!(
            base_reserve > 0 && base_reserve <= TOKEN_TOTAL_SUPPLY,
            FairError::CurveShapeMismatch
        );
        // No threshold on how much the pool has already sold: registration and creation are separate transactions, so any threshold would void tokens registered one step late, and front-running cannot be stopped anyway because the pool is publicly buyable. The address anchor plus the shape check already prove this is the pool DBC built for this token from this table.


    }

    Ok(())
}

/// Read (mint, holder) from raw SPL or Token-2022 account data: mint at 0..32, owner at 32..64, amount at 64..72.

fn token_account_mint_holder(acc: &UncheckedAccount) -> Result<(Pubkey, Pubkey)> {
    let data = acc.try_borrow_data()?;
    require!(data.len() >= WSOL_ACCOUNT_LEN, FairError::CurveShapeMismatch);
    let mut mint = [0u8; 32];
    mint.copy_from_slice(&data[0..32]);
    let mut holder = [0u8; 32];
    holder.copy_from_slice(&data[32..64]);
    Ok((Pubkey::new_from_array(mint), Pubkey::new_from_array(holder)))
}

/// After migration, bind the DAMM pool and the permanently locked position, and start the mother token's vesting clock.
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

    /// Operator for the first bind: must be config.ops.
    ///
    /// Binding is effectively choosing the position: once TokenConfig.pool is written it is sealed by PoolAlreadyBound, a wrong choice is unrecoverable, and cp-amm lets anyone open their own position on the same pool. Measured locally on 2026-12-13: an attacker opened a position, locked one unit of liquidity permanently, then called bind_pool and the protocol recorded the attacker's position as its own migration position. So this step cannot be open to just anyone.



    ///
    /// Note that this is not an on-chain proof that the position was created by this migration; a real proof needs introspection inside the migration instruction, which is outside a single-patch scope. This round closes the gap with an ops-authorized first bind, and the residual risk is compromise of the ops key.

    pub operator: Signer<'info>,

    /// CHECK: external AMM program
    pub damm_program: UncheckedAccount<'info>,

    /// CHECK: pool
    pub pool: UncheckedAccount<'info>,

    /// CHECK: permanently locked position
    pub position: UncheckedAccount<'info>,

    pub position_nft: InterfaceAccount<'info, Mint>,


    /// CHECK: pool vault a. Mint and holder are parsed by hand here rather than relying on Anchor's token program inference.
    pub vault_a: UncheckedAccount<'info>,
    /// CHECK: pool vault b (same as above)
    pub vault_b: UncheckedAccount<'info>,

    pub token_a_program: Interface<'info, TokenInterface>,
    pub token_b_program: Interface<'info, TokenInterface>,
}

pub fn bind_pool(ctx: Context<BindPool>) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    // Position selection authority: must be config.ops. No other address, admin included, may do it; admin handles upgrades and upgrade authority while ops handles fund movements, and the two never mix.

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

    // The two sides of the pool must be exactly this token and WSOL, with vault holder and mint matching. Token accounts are parsed by hand because Anchor's inference of which token program to use would misjudge a DAMM pool, where one vault is Token-2022 and the other SPL Token.


    let mint_key = ctx.accounts.mint.key();
    let (mint_a, holder_a) = token_account_mint_holder(&ctx.accounts.vault_a)?;
    let (mint_b, holder_b) = token_account_mint_holder(&ctx.accounts.vault_b)?;
    // Only one orientation is accepted: vault_a must be this token and vault_b must be WSOL, matching the assertion on the pool account data below.
    require!(
        mint_a == mint_key && mint_b == WSOL_MINT,
        FairError::CurveShapeMismatch
    );
    // Vault holders come in two shapes: for a DBC curve pool the pool account itself holds them, and for a DAMM v2 pool the program's pool_authority PDA holds them, not the pool. Either way they must be the token and WSOL pair with consistent ownership.



    let (damm_authority, _) =
        Pubkey::find_program_address(&[DAMM_POOL_AUTHORITY_SEED], &a.program);
    let pool_key = ctx.accounts.pool.key();
    let by_pool = holder_a == pool_key && holder_b == pool_key;
    let by_damm = holder_a == damm_authority && holder_b == damm_authority;
    require!(by_pool || by_damm, FairError::CurveShapeMismatch);
    // The account itself must be owned by a token program. Reading the first 72 bytes without checking owner would let a hand-made account carrying this token and WSOL in its data pass every earlier mint and pair check.

    let token_like = |k: &Pubkey| *k == anchor_spl::token::ID || *k == anchor_spl::token_2022::ID;
    require!(
        token_like(ctx.accounts.vault_a.owner) && token_like(ctx.accounts.vault_b.owner),
        FairError::CurveShapeMismatch
    );

    // The position NFT must have 0 decimals and a supply of 1, and the pool must hold it for the lock to be permanent.
    require!(ctx.accounts.position_nft.decimals == 0, FairError::InvalidParameter);
    require!(
        ctx.accounts.position_nft.supply == 1,
        FairError::InvalidParameter
    );

    // Hardening 1: the position is uniquely determined by the NFT, and the pool recorded inside it must be the pool passed in. Anchoring the PDA alone is not enough, because cp-amm lets anyone open a position on any pool and collect its fees, so this position being ours has to be proven by the pool field inside it.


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
        // The permanently locked amount inside the position must really be greater than zero. Matching pool and NFT is not enough: an empty position with permanent_locked_liquidity = 0 also passes the address checks, and after binding the liquidity that add_liquidity_vault contributes could be withdrawn by the creator, leaving the permanent lock as an empty phrase.


        require!(
            u128_at(&data, a.position_locked_liq_off as usize)? > 0,
            FairError::InvalidPosition
        );
    }

    // Hardening 2: the NFT must sit under this protocol's own PDA. At migration DBC pays the position NFT to the pool creator's ordinary token account rather than to the (creator, nft) ATA, and that account's authority is the PDA, which nobody off-chain can sign for, so transfer-then-bind is impossible from a client (measured locally on 2026-12-09: Transfer owner does not match). Instead three data fields are checked: mint = position_nft, owner = the expected PDA for this token, amount = 1, and the account is owned by a token program. The expected owner branches exactly as the creator does at pool creation, the same convention as fees.rs: config for the mother, the token's own token_config for a child, since putting every child under config would pool all their money and break the per-token 85% split. Both targets are this program's PDAs that nobody off-chain can sign for, so an NFT that lands there can never come out, and whoever binds their own position hands it to the protocol and can no longer collect its fees, which cuts the path where add-liquidity money is withdrawn by the creator. Cross-token reuse fails too: a child only accepts its own token_config and another token's position is rejected by the owner comparison. remaining[0] is the NFT holding account and remaining[1] is curve_pool.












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

    // Hardening 3: the pool must be the one DBC migrated out of this curve. Requiring only that the owner is DAMM and the vaults hold this token and WSOL can be bypassed: anyone can build a real DAMM pool for the token, bind to it, and every 5 SOL from add_liquidity_vault would flow into that pool. The migration target is uniquely determined by the PDA of [b-pool, migration config, this token, WSOL].



    //
    // Note: pool.creator must not be used as anti-front-running proof. In cp-amm's initializePool the creator is a non-signer field that the caller can fill with any value (pointed out in the 2026-12-10 review; the old comment here was wrong). The real guarantee is four checks together: the pool address must equal the PDA derived above, so nobody can build a same-name pool at another address; the position NFT owner must be this token's own custodian (config or token_config); the position's permanent_locked_liquidity must be greater than zero, since an empty position can be withdrawn by the creator at any time; and the caller must be config.ops, where position selection was closed in the 2026-12-13 P0-2 fix. The third check is not equality with the pool's total permanent lock, because that total accumulates across positions and anyone locking dust on the same pool would break the equality forever, turning it into a cheap way to block binding. That is also why no total-lock field is registered and no offset was added to AllowedDamm. Front-running initialization of a pool at a PDA address is impossible, since only cp-amm itself can sign that address into existence.










    {
        // The DBC program address is not hardcoded: it is the owner of curve_pool, already validated against the whitelist at launch, and pool_authority is derived from it on the spot.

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

        // The pool's two mints are accepted in one direction only: token_a is this token and token_b is WSOL. The mother pool 7hApgAoogPVuPhUFGKdVU8yTYsMrnzMoTeH1Cyd84hrc measured on the local chain has exactly this orientation, and the swaps in burn_buyback and add_liquidity_vault hardcode mint_a as the token and mint_b as WSOL. Allowing both orders earlier left a branch where binding succeeded and all three instructions then failed, so the check is one-way now and the bad branch is gone at the source.




        let pool_key = ctx.accounts.pool.key();
        let pool_owner = *ctx.accounts.pool.owner;
        let data = ctx.accounts.pool.try_borrow_data()?;
        // The rule is shared with claim_pool_fee, burn_buyback and add_liquidity_vault: whichever whitelist record is passed in, the pool must derive from that record's config, and owner, discriminator, length, layout version and the post-migration 0.5% fee are checked along the way.


        verify_damm_pool(a, &pool_owner, &mint_key, &pool_key, &data)?;

        let token_a = pubkey_at(&data, a.pool_token_a_mint_off as usize)?;
        let token_b = pubkey_at(&data, a.pool_token_b_mint_off as usize)?;
        require!(
            token_a == mint_key && token_b == WSOL_MINT,
            FairError::CurveShapeMismatch
        );
        // The two vaults passed in must be the ones recorded in the pool, not any token accounts whose mints happen to match. claim_pool_fee and add_liquidity_vault later use these addresses as CPI targets, so one wrong binding sends money into an account someone prepared with the same mint.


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

        // Hardening 4: the cp-amm config used for migration must be whitelisted, controlled and owned by DBC. remaining[2] is the cp-amm Config. Requiring only that it is controlled (non-default authority) does not stop a third party from front-running with their own controlled config; it must also be the one registered by allow_damm (equal config.key) and its pool_creator_authority must be this pool's DBC program pool_authority, derived on the spot, for the pool to be provably produced only by DBC migration.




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

    // The mother token's 5% vesting clock starts here, once migration is complete and the leftover is being or has been withdrawn into dev_vault. Starting it at registration would let the cliff run out early and shrink the lock.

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
