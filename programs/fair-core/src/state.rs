use anchor_lang::prelude::*;

/// Global singleton. All vault addresses are registered once here; every other instruction only compares addresses.
#[account]
#[derive(InitSpace)]
pub struct Config {
    /// Admin authority (a multisig on mainnet).
    pub admin: Pubkey,
    /// Candidate for the two-step transfer.
    pub pending_admin: Pubkey,
    /// Mother mint, written once by create_mother_mint.
    pub mother_mint: Pubkey,
    /// Final owner of the 5% reserve; immutable after initialization.
    pub dev_beneficiary: Pubkey,
    /// Recipient of the operations vault (multisig), changeable.
    pub ops_owner: Pubkey,
    /// Holder of dividend signing rights (cold wallet now, multisig later), changeable.
    pub dividend_authority: Pubkey,

    pub burn_vault: Pubkey,
    pub dividend_vault: Pubkey,
    pub liq_vault: Pubkey,
    pub ops_vault: Pubkey,
    /// On-chain home of the 5% reserve: it only acts as owner, and the curve program withdraws the leftover into its ATA.
    pub dev_vault: Pubkey,

    // v1 drops the earlier sol_buffer and buyback_buffer accounts: the two legs no longer need intermediate accounts, since burn goes through burn_vault and vaults are paid by plain System transfers, so keeping them would only add two never-read addresses.


    /// Timestamp when the mother curve finished migrating; start of the developer vesting clock, written by bind_pool.
    pub mother_created_at: i64,
    /// Amount of the 5% reserve already released, in base units.
    pub dev_released: u64,
    /// Number of launched tokens, including the mother.
    pub token_count: u64,
    /// Dividend opened but not yet claimed (lamports): increased on open, decreased on claim, and the unclaimed part returned on close. The vault holds a single balance, so without this ledger several rounds could promise the same lamports twice.

    pub dividend_outstanding: u64,
    pub paused: bool,
    pub bump: u8,
    /// Buyback executor (keeper hot key); only it may call burn_buyback. A buyback is a market buy of the mother token followed by a burn, so no value leaves the protocol, but a predictable timing or size would let others front-run it; single-signer execution hides when the next buy happens. Appended at the end of the struct so no existing offset moves.



    pub ops: Pubkey,
}

/// The three exits for the child token's 85%, locked at launch and immutable afterwards.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, PartialEq, Eq, InitSpace, Debug)]
pub enum ExitMode {
    /// Pay the creator directly.
    Creator,
    /// Return to the mother token's liquidity vault.
    MotherLiquidity,
    /// Custom exit: the 85% goes directly to a program account chosen by the creator. Same convention as the earlier FeeRoute, transfer only with no CPI into the external program.

    External,
}

/// One per token, mother or child, derived from the mint.
#[account]
#[derive(InitSpace)]
pub struct TokenConfig {
    pub mint: Pubkey,
    pub creator: Pubkey,
    pub is_mother: bool,

    /// On-chain metadata read directly by the frontend, with no external metadata program involved.
    pub name: [u8; 32],
    pub symbol: [u8; 10],
    pub uri: [u8; 200],

    pub exit_mode: ExitMode,
    /// In External mode, where the 85% goes: it must be held by a program rather than a plain wallet, checked at creation. Default for the other modes.

    pub exit_program: Pubkey,
    /// Legacy field: an early design used it to pin a CPI data hash, and after switching to direct transfers it is never read. Kept only to preserve the ABI and account layout; no check requires it to be non-zero.

    pub exit_data_hash: [u8; 32],

    pub curve_pool: Pubkey,
    pub curve_config: Pubkey,

    pub pool: Pubkey,
    pub position: Pubkey,
    pub position_nft: Pubkey,

    pub init_at: i64,
    pub migrated: bool,
    pub bump: u8,
}

/// Curve whitelist: one row per (dbc_program, dbc_config) carrying the offsets needed to read its shape. pool_* offsets are read from the curve pool account and cfg_* from the pool config account; zero means that check is skipped. Switching pools only needs a new row, with no bytecode change and the upgrade authority renouncable.


#[account]
#[derive(InitSpace)]
pub struct AllowedCurve {
    pub dbc_program: Pubkey,
    pub dbc_config: Pubkey,
    /// Pool PDA seed prefix, for example pool.
    pub pool_seed: [u8; 8],
    pub pool_seed_len: u8,
    /// Whether the mints are sorted descending (true means the first mint is the larger one).
    pub sort_desc: bool,

    /// Config address recorded in the pool; must equal this row's dbc_config.
    pub pool_config_off: u16,
    /// Pool creator.
    pub pool_creator_off: u16,
    /// Pool base mint; must be the token being registered.
    pub pool_base_mint_off: u16,
    /// Pool base reserve; must equal supply minus leftover.
    pub pool_base_reserve_off: u16,
    /// Pool quote reserve, snapshotted at registration as the initial raise.
    pub pool_quote_reserve_off: u16,

    /// Leftover receiver in the pool config; for the mother it must equal this program's dev_vault.
    pub cfg_leftover_off: u16,
    /// Migration threshold in the pool config; must equal 400 SOL.
    pub cfg_threshold_off: u16,
    /// Total supply in the pool config; must equal 1,000,000,000 with 6 decimals.
    pub cfg_supply_off: u16,
    /// Offset of the starting fee rate in the pool config (DBC cliff fee numerator, 1e9 recorded as 100%). allow_curve reads the real value at this offset and compares it with the contract constant, instead of writing a constant into a table and comparing it with itself.


    pub cfg_fee_off: u16,

    // Economic parameters declared at registration; the program writes them from contract constants and the caller cannot set them. The fee rates are kept here so the declared rates, including the curve-phase rate in bps, are readable on-chain. Curve and pool ratios (65/30/5 and 70/30) and the migration lock are not recorded: DBC's config account has no swap_base_amount field, since the SDK folds it into the curve parameters, so it cannot be read or checked and would only become a self-declaration nobody validates. Those ratios are asserted offline by create-configs.mjs.







    pub fee_bps_curve: u16,
    /// Post-migration fee rate (bps).
    pub fee_bps_post: u16,

    pub active: bool,
    pub bump: u8,
}

/// DAMM program whitelist.
///
/// One record per generation of cp-amm layout plus migration config: all offsets, expected fees and CPI discriminators live here and none are hardcoded. When the external program changes layout the action is to build a new config, add a record and let new tokens use it, while old records keep serving old tokens, with no bytecode change and a renouncable upgrade authority. The earlier design failed exactly because it hardcoded external addresses and stalled as soon as they changed after the authority was renounced.



#[account]
#[derive(InitSpace)]
pub struct AllowedDamm {
    pub program: Pubkey,
    /// The DAMM config the curve migrates into. Together with this token and WSOL it derives the migration pool, and bind_pool compares strictly so a token cannot be bound to somebody else's pool, where the automatic add-liquidity SOL would end up.

    pub migration_config: Pubkey,

    // Pool account layout, filled by admin at registration and all forced non-zero.
    pub pool_cliff_fee_off: u16,
    pub pool_token_a_mint_off: u16,
    pub pool_token_b_mint_off: u16,
    pub pool_token_a_vault_off: u16,
    pub pool_token_b_vault_off: u16,
    pub pool_collect_fee_mode_off: u16,
    pub pool_creator_off: u16,

    // Position account layout.
    pub position_pool_off: u16,
    pub position_locked_liq_off: u16,

    // Economic values: the fee numerator this pool generation should carry (1e9 = 100%). Our own DBC table writes migratedPoolFee into the pool at migration, independent of the cp-amm config, so the check happens on the pool account.


    pub expected_pool_fee: u64,
    /// Byte value of collect_fee_mode for this generation; migration pools are always OnlyB.
    pub collect_fee_mode_only_b: u8,

    // CPI discriminators (instruction ABI). Account order still comes from the code and changing it is a protocol-level upgrade.
    pub disc_swap: [u8; 8],
    pub disc_add_liquidity: [u8; 8],
    pub disc_permanent_lock: [u8; 8],
    pub disc_claim_fee: [u8; 8],

    pub active: bool,
    pub bump: u8,
}

/// Exact registration of an External exit: the 85% of one External child may only be paid to its destination account.
///
/// 2026-12-13 review P0-01: previously only the rule that the owner is some program was enforced, with no registry, and remaining_accounts[0] was simultaneously required to equal and to differ from exit_program, so the normal path always failed. It is now governance registration plus an exact address: the PDA derives from the destination, its owner must be owner_program at registration time, and it may not be an executable, one of our own accounts, a token account or an upgrade-loader account. Changing the destination requires a new registration, and no field edit can bypass it.




#[account]
#[derive(InitSpace)]
pub struct AllowedExit {
    /// The single 85% recipient, the account written into TokenConfig.exit_program.
    pub destination: Pubkey,
    /// Owner program of the destination; a plain wallet is owned by the System program.
    pub owner_program: Pubkey,
    pub active: bool,
    pub bump: u8,
}

/// Per-launch receipt, prevents double accounting.
#[account]
#[derive(InitSpace)]
pub struct LaunchReceipt {
    pub mint: Pubkey,
    pub mother_mint: Pubkey,
    pub pool: Pubkey,
    pub creator: Pubkey,
    pub is_mother: bool,
    /// Cumulative lamports raised on the curve, read from the quote reserve snapshot.
    pub raised_lamports: u64,
    pub at_slot: u64,
    pub at_time: i64,
    pub bump: u8,
}

/// One dividend round; the root is produced off-chain from a real wallet snapshot.
#[account]
#[derive(InitSpace)]
pub struct DividendRound {
    pub id: u64,
    pub root: [u8; 32],
    pub total_lamports: u64,
    pub claimed_lamports: u64,
    pub snapshot_slot: u64,
    pub created_at: i64,
    pub closed: bool,
    pub bump: u8,
}

/// Per-round per-address claim record, which exists once claimed.
#[account]
#[derive(InitSpace)]
pub struct DividendClaim {
    pub round_id: u64,
    pub claimant: Pubkey,
    pub amount: u64,
    pub bump: u8,
}
