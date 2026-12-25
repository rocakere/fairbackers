//! Global constants. No external address literals except WSOL_MINT and our own vaults and PDAs.

use anchor_lang::prelude::*;

// ---------- PDA seeds ----------
pub const CONFIG_SEED: &[u8] = b"config";
pub const TOKEN_CONFIG_SEED: &[u8] = b"token_config";
pub const ALLOWED_CURVE_SEED: &[u8] = b"allowed_curve";
pub const ALLOWED_DAMM_SEED: &[u8] = b"allowed_damm";
/// PDA prefix for External exit registry entries, derived from the destination account.
pub const ALLOWED_EXIT_SEED: &[u8] = b"allowed_exit";
pub const LAUNCH_RECEIPT_SEED: &[u8] = b"launch_receipt";
pub const DIVIDEND_ROUND_SEED: &[u8] = b"dividend_round";
pub const DIVIDEND_CLAIM_SEED: &[u8] = b"dividend_claim";

pub const BURN_VAULT_SEED: &[u8] = b"burn_vault";
pub const DIVIDEND_VAULT_SEED: &[u8] = b"dividend_vault";
pub const LIQ_VAULT_SEED: &[u8] = b"liq_vault";
pub const OPS_VAULT_SEED: &[u8] = b"ops_vault";
pub const DEV_VAULT_SEED: &[u8] = b"dev_vault";

// ---------- The only allowed mint literal ----------
pub const WSOL_MINT: Pubkey = pubkey!("So11111111111111111111111111111111111111112");

// Supply and vesting. Mother and child share this shape: 1,000,000,000 tokens with 6 decimals.

pub const TOKEN_TOTAL_SUPPLY: u64 = 1_000_000_000 * 1_000_000;
pub const TOKEN_DECIMALS: u8 = 6;

/// The mother token reserves 5% for the developer; child tokens reserve nothing.
pub const DEV_RESERVE_BPS: u16 = 500;
/// Vesting lock. Production schedule (matches whitepaper 2.7): 180-day cliff, then 10% of total every 30 days, ten tranches of 5,000,000 tokens, fully released on day 480. This is a step schedule, not linear: nothing can be claimed before day 210.


///
/// Local development builds use the local-fast-vest feature (60s cliff, one tranche per 60s); default builds always use the production schedule.

#[cfg(feature = "local-fast-vest")]
pub const DEV_CLIFF_SECS: i64 = 60;
#[cfg(feature = "local-fast-vest")]
pub const DEV_PERIOD_SECS: i64 = 60;
#[cfg(not(feature = "local-fast-vest"))]
pub const DEV_CLIFF_SECS: i64 = 180 * 86_400;
#[cfg(not(feature = "local-fast-vest"))]
pub const DEV_PERIOD_SECS: i64 = 30 * 86_400;
/// Number of release tranches: 10 x 10% = 100%.
pub const DEV_PERIODS: u64 = 10;

// Fee rates, hardcoded with no setter. The curve phase takes 1.5%.

pub const FEE_BPS_CURVE: u16 = 150;
/// Post-migration: 0.5%.
pub const FEE_BPS_POST: u16 = 50;
/// DBC fee denominator: cliff_fee_numerator records 100% as 1e9. allow_curve converts the on-chain value into bps and compares it with FEE_BPS_CURVE.

pub const DBC_FEE_DENOMINATOR: u64 = 1_000_000_000;

// Fee split, hardcoded with no setter.
pub const BPS_DENOM: u64 = 10_000;

/// Fixed launch fee: 0.01 SOL transferred from the payer into config.ops_vault. It is a constant with no setter, because a mutable fee would defeat the freeze. Only tokens registered through create_child_token pay it; pools created directly on the curve program never receive curve-fee share or migration binding.



pub const CREATE_FEE_LAMPORTS: u64 = 10_000_000;

/// Mother token split 4/3/2/1: burn, dividend, liquidity, operations.
pub const MOTHER_BURN_BPS: u16 = 4_000;
pub const MOTHER_DIVIDEND_BPS: u16 = 3_000;
pub const MOTHER_LIQ_BPS: u16 = 2_000;
pub const MOTHER_OPS_BPS: u16 = 1_000;

/// Child token split 85/10/5: creator, mother burn, mother liquidity.
pub const CHILD_CREATOR_BPS: u16 = 8_500;
pub const CHILD_BURN_BPS: u16 = 1_000;
pub const CHILD_LIQ_BPS: u16 = 500;

// Auto-execution thresholds. Burn and add-liquidity run automatically only when the vault balance exceeds 5 SOL.

pub const AUTO_EXEC_MIN_LAMPORTS: u64 = 5 * 1_000_000_000;

// Dividend rounds. Minimum 20 SOL to open a round, because below that the payout cannot even cover rent for hundreds of addresses.


pub const DIVIDEND_MIN_LAMPORTS: u64 = 20 * 1_000_000_000;
/// Per-round cap: at most 200 SOL per round; the rest stays in the vault for the next one.
pub const DIVIDEND_MAX_LAMPORTS: u64 = 200 * 1_000_000_000;

// Guardrails on vault spending. Slippage buffer on the buy half of add-liquidity: the contract recomputes the theoretical output from live pool reserves and applies this discount as a floor, and caller-supplied min_* can only tighten it.


///
/// Measured in the 2026-12-12 review: the closed-form damm_pool_min_out excludes fees, while cp-amm charges base plus dynamic fees (2.411% on the local pool). At 300 bps the floor already used 99.4% of the tradable amount, so small fee or price moves made buyback and add-liquidity revert permanently.



///
/// Raised to 600 bps: floor = theoretical x 94%, leaving about 3.6% after the 2.411% fee gap, the same order as the 10% buyback tolerance. The proper fix (deducting fees before applying slippage) needs new instruction arguments and is scheduled for v1.1, outside the freeze window.


pub const MAX_SLIPPAGE_BPS: u64 = 600;

/// Buyback cap per call: at most 5 SOL from the burn vault per buyback, then stop. Batching means a temporarily thin pool only gets one small buy at a worse price and the vault is never drained at once.

pub const BUYBACK_MAX_LAMPORTS: u64 = 5 * 1_000_000_000;

/// On-chain slippage floor for buyback (bps), same onchain_min_out logic as the add-liquidity buy side: theoretical output from live reserves times this discount, and a caller-supplied min_fair_out can only be stricter. 10% here versus 3% on add-liquidity because buyback has no frontend to re-quote; even then an ops key acting outside 10% cannot push a trade through.



pub const BUYBACK_SLIPPAGE_BPS: u64 = 1_000;

/// Lower bound (bps) on how much of the pairing budget must actually be spent, otherwise the call is buy-without-pairing. Set to 90% rather than 95% because the keeper quotes 97% of the pairing budget, leaving room for pool fees, rounding and a 3% quote tolerance, while a tiny delta is still rejected.




pub const MIN_PAIR_USED_BPS: u64 = 9_000;

// Hardcoded cp-amm migration parameters. Pool fee as recorded in the cp-amm pool account: 1e9 is 100%, so 0.5% = 5,000,000, derived directly from FEE_BPS_POST so the two constants cannot drift apart.


pub const DAMM_POOL_FEE_NUMERATOR: u64 = FEE_BPS_POST as u64 * (DBC_FEE_DENOMINATOR / 10_000);
/// collect_fee_mode value for cp-amm v2, which charges the b-side fee only.
pub const DAMM_COLLECT_FEE_MODE_ONLY_B: u8 = 1;
/// Discriminators for the four CPIs are pinned here: allow_damm registration must match them exactly, so an admin cannot choose which instruction gets called. Changing the AMM version requires upgrading the contract, and that is written into the runbook as a trigger condition.


pub const DAMM_DISC_SWAP: [u8; 8] = [248, 198, 158, 145, 225, 117, 135, 200];
pub const DAMM_DISC_ADD_LIQUIDITY: [u8; 8] = [181, 157, 89, 67, 143, 182, 52, 72];
pub const DAMM_DISC_PERMANENT_LOCK: [u8; 8] = [165, 176, 125, 6, 231, 171, 186, 213];
pub const DAMM_DISC_CLAIM_FEE: [u8; 8] = [180, 38, 154, 17, 133, 33, 162, 211];

// Two quoting inputs rather than layout parameters: they decide whether the floor is computed correctly, so they are pinned in the bytecode instead of being registered by admin. Offsets were accumulated field by field from the official cp-amm Pool struct and cross-checked against the mint, vault, collect_fee_mode and creator offsets already recorded in AllowedDamm: 168, 200, 232, 264, 484 and 648 all line up.





pub const DAMM_POOL_LIQUIDITY_OFF: usize = 360;
pub const DAMM_POOL_SQRT_PRICE_OFF: usize = 456;
pub const DAMM_POOL_MIN_LEN: usize = 1112;
/// Supported cp-amm pool layout version (offset 696, u8). An external layout bump requires upgrading this program first; fixed-offset reads cannot adapt automatically and would read shifted fields.

pub const DAMM_POOL_LAYOUT_VERSION_OFF: usize = 696;
pub const DAMM_POOL_LAYOUT_VERSION: u8 = 1;
/// Anchor discriminator of account:Pool, pinned to reject other accounts with the same length and owner.
pub const DAMM_POOL_DISC: [u8; 8] = [241, 154, 109, 4, 17, 177, 109, 188];

/// Offset of pool_creator_authority in the cp-amm Config account, including the 8-byte discriminator. When the field is not the System program default address, only that authority can create pools against this config, which lets bind_pool make the rule that the migration pool can only be created by DBC checkable on-chain.


pub const DAMM_CONFIG_CREATOR_AUTH_OFF: usize = 40;
/// Current cp-amm Config account length (328 bytes measured on devnet).
pub const DAMM_CONFIG_MIN_LEN: usize = 328;
/// Anchor discriminator of cp-amm Config (measured on devnet 2026-12-11 against A8gMrE...tck). Owner plus length is not enough, since any account of 328 bytes or more under cp-amm with a non-default authority would pass; the discriminator also pins whether this really is a Config.


pub const DAMM_CONFIG_DISC: [u8; 8] = [155, 12, 170, 224, 30, 250, 204, 130];

// Default curve account offsets, used only when allow_curve writes a record; at runtime the AllowedCurve record is authoritative. The two offset sets were measured byte by byte on devnet 2026-12-08: VirtualPool carries pool_config 72, creator 104 and base_mint 136.



//     base_reserve 232 / quote_reserve 240
// PoolConfig carries leftover_receiver 72 and migration_quote_threshold 264.
//     total_token_supply 344
pub const DEFAULT_POOL_CONFIG_OFF: u16 = 72;
pub const DEFAULT_POOL_CREATOR_OFF: u16 = 104;
pub const DEFAULT_POOL_BASE_MINT_OFF: u16 = 136;
pub const DEFAULT_POOL_BASE_RESERVE_OFF: u16 = 232;
pub const DEFAULT_POOL_QUOTE_RESERVE_OFF: u16 = 240;

pub const DEFAULT_CFG_LEFTOVER_OFF: u16 = 72;
pub const DEFAULT_CFG_THRESHOLD_OFF: u16 = 264;
pub const DEFAULT_CFG_SUPPLY_OFF: u16 = 344;

pub const DEFAULT_POOL_SEED: [u8; 8] = *b"pool\0\0\0\0";
pub const DEFAULT_POOL_SEED_LEN: u8 = 4;

// Curve and migration (design items 13 and 14). Mother: 65% on the curve, 30% into the pool, 5% reserved; child: 70% on the curve, 30% into the pool.

pub const MOTHER_CURVE_BPS: u16 = 6_500;
pub const MOTHER_POOL_BPS: u16 = 3_000;
pub const CHILD_CURVE_BPS: u16 = 7_000;
pub const CHILD_POOL_BPS: u16 = 3_000;
/// Supply the curve cannot sell: 5% for the mother (50,000,000 tokens) and 0 for children. This is not a reserve deduction at pool creation: all 1,000,000,000 tokens are minted into the base vault and base reserve equals the full supply, so the 5% is simply unsellable by the curve and later withdrawn as leftover into dev_vault. Recorded here for reference only; the contract does not use it to compute reserves.



pub const MOTHER_LEFTOVER_BPS: u16 = 500;
pub const CHILD_LEFTOVER_BPS: u16 = 0;
/// The pooled portion is locked permanently and the creator keeps no withdrawable share.
pub const MIGRATION_LOCK_BPS: u16 = 10_000;
/// Migration threshold: 400 SOL.
pub const MIGRATION_QUOTE_THRESHOLD: u64 = 400 * 1_000_000_000;

// DBC internal PDA seeds and claim instructions. Only seeds appear here, never address literals: program ids come from the whitelist and PDAs are derived at runtime. Verified on devnet 2026-12-08: [pool_authority] is DBC's pool authority and [token_vault, mint, pool] are the two pool vaults.



pub const DBC_POOL_AUTHORITY_SEED: &[u8] = b"pool_authority";
/// DAMM v2's pool authority uses the same seed literal (different program, so a different address); post-migration vaults are held by it, not by the pool.

pub const DAMM_POOL_AUTHORITY_SEED: &[u8] = b"pool_authority";
/// DAMM v2 position accounts are PDAs of [b"position", nft_mint]; verified on the local chain 2026-12-08 by reverse-deriving a real position account.

pub const DAMM_POSITION_SEED: &[u8] = b"position";
/// DAMM v2 pool addresses are PDAs of [b"pool", migration config, token_a_mint, token_b_mint] with the two mints sorted by bytes, the same shape as DBC; verified on the local chain 2026-12-08 against a real pool.

pub const DAMM_POOL_SEED: &[u8] = b"pool";

// DAMM pool account layout. These offsets are no longer in the code: every cp-amm layout change is absorbed by adding an allowed_damm record, with no bytecode change and the upgrade authority renouncable. Values below are for the current generation, cp-amm v2, measured byte by byte on the local chain 2026-12-08.


//   token_a_mint@168  token_b_mint@200  token_a_vault@232  token_b_vault@264
//   collect_fee_mode@484(1=OnlyB)  creator@648  cliff_fee@8(0.5% = 5_000_000 / 1e9)
//   position: pool@8  permanent_locked_liquidity@184
// They now appear only as registration arguments in scripts/bootstrap-mother.mjs; on-chain records are authoritative.

pub const DBC_EVENT_AUTHORITY_SEED: &[u8] = b"__event_authority";
pub const DBC_TOKEN_VAULT_SEED: &[u8] = b"token_vault";
/// `claim_creator_trading_fee(max_amount_a: u64, max_amount_b: u64)`
pub const DBC_CLAIM_CREATOR_TRADING_FEE_DISC: [u8; 8] = [82, 220, 250, 189, 3, 85, 107, 45];
/// WSOL ATA account length, used to strip rent round-trips out of net income.
pub const WSOL_ACCOUNT_LEN: usize = 165;

// ---------- Misc ----------
pub const MAX_EXIT_DATA_LEN: usize = 256;
pub const MAX_PROOF_LEN: usize = 24;
