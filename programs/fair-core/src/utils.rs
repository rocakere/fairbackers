//! Hand-rolled CPI helpers and byte readers. No third-party SDK is pulled in.

use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::invoke_signed;

/// Token transfer (Token / Token-2022 instruction 3).
pub fn transfer_signed<'info>(
    token_program: &AccountInfo<'info>,
    from: &AccountInfo<'info>,
    to: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    amount: u64,
    signer_seeds: &[&[&[u8]]],
) -> Result<()> {
    let mut data = Vec::with_capacity(9);
    data.push(3u8);
    data.extend_from_slice(&amount.to_le_bytes());
    let ix = Instruction {
        program_id: *token_program.key,
        accounts: vec![
            AccountMeta::new(*from.key, false),
            AccountMeta::new(*to.key, false),
            AccountMeta::new_readonly(*authority.key, true),
        ],
        data,
    };
    let infos = [
        from.clone(),
        to.clone(),
        authority.clone(),
        token_program.clone(),
    ];
    invoke_signed(&ix, &infos, signer_seeds)?;
    Ok(())
}

/// Burn (Token instruction 8): really reduces the supply and requires the holder's signature.
pub fn burn_signed<'info>(
    token_program: &AccountInfo<'info>,
    account: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    owner: &AccountInfo<'info>,
    amount: u64,
    signer_seeds: &[&[&[u8]]],
) -> Result<()> {
    let mut data = Vec::with_capacity(9);
    data.push(8u8);
    data.extend_from_slice(&amount.to_le_bytes());
    let ix = Instruction {
        program_id: *token_program.key,
        accounts: vec![
            AccountMeta::new(*account.key, false),
            AccountMeta::new(*mint.key, false),
            AccountMeta::new_readonly(*owner.key, true),
        ],
        data,
    };
    let infos = [
        account.clone(),
        mint.clone(),
        owner.clone(),
        token_program.clone(),
    ];
    invoke_signed(&ix, &infos, signer_seeds)?;
    Ok(())
}

/// Close a token account and send its rent lamports to the given account (Token instruction 9). This is also how wSOL is unwrapped.
pub fn close_account_signed<'info>(
    token_program: &AccountInfo<'info>,
    account: &AccountInfo<'info>,
    destination: &AccountInfo<'info>,
    owner: &AccountInfo<'info>,
    signer_seeds: &[&[&[u8]]],
) -> Result<()> {
    let ix = Instruction {
        program_id: *token_program.key,
        accounts: vec![
            AccountMeta::new(*account.key, false),
            AccountMeta::new(*destination.key, false),
            AccountMeta::new_readonly(*owner.key, true),
        ],
        data: vec![9u8],
    };
    let infos = [
        account.clone(),
        destination.clone(),
        owner.clone(),
        token_program.clone(),
    ];
    invoke_signed(&ix, &infos, signer_seeds)?;
    Ok(())
}

/// Read a Pubkey at offset off in any account's data.
pub fn pubkey_at(data: &[u8], off: usize) -> Result<Pubkey> {
    require!(data.len() >= off + 32, crate::errors::FairError::CurveShapeMismatch);
    let mut buf = [0u8; 32];
    buf.copy_from_slice(&data[off..off + 32]);
    Ok(Pubkey::new_from_array(buf))
}

/// Read a little-endian u64 at offset off in any account's data.
pub fn u64_at(data: &[u8], off: usize) -> Result<u64> {
    require!(data.len() >= off + 8, crate::errors::FairError::CurveShapeMismatch);
    let mut buf = [0u8; 8];
    buf.copy_from_slice(&data[off..off + 8]);
    Ok(u64::from_le_bytes(buf))
}

/// Read a little-endian u128 at offset off in any account's data.
pub fn u128_at(data: &[u8], off: usize) -> Result<u128> {
    require!(data.len() >= off + 16, crate::errors::FairError::CurveShapeMismatch);
    let mut buf = [0u8; 16];
    buf.copy_from_slice(&data[off..off + 16]);
    Ok(u128::from_le_bytes(buf))
}

/// Split by bps with the whole remainder going to the last share, so the parts always sum to the input.
pub fn split_bps(total: u64, parts: &[u16]) -> [u64; 4] {
    let mut out = [0u64; 4];
    let mut used = 0u64;
    let n = parts.len().min(4);
    for i in 0..n {
        if i + 1 == n {
            out[i] = total.saturating_sub(used);
        } else {
            let v = total.saturating_mul(parts[i] as u64) / crate::constants::BPS_DENOM;
            out[i] = v;
            used = used.saturating_add(v);
        }
    }
    out
}

/// The DAMM pool must be exactly the one derived from this whitelist record's migration_config.
///
/// Checking only active and program is not enough: once several config records can exist under one program, any registered record would pass and the check would degrade into this program once registered some config. Here the pool is derived on the spot from the passed record's own config and an error is raised if it does not match, the same rule as bind_pool.


pub fn verify_damm_pool(
    allowed: &crate::state::AllowedDamm,
    pool_owner: &Pubkey,
    mint: &Pubkey,
    pool: &Pubkey,
    pool_data: &[u8],
) -> Result<()> {
    // Account identity is pinned at the byte level first: owner must be the external program in this record, the discriminator must be account Pool, the length must cover the current layout and the version must be one this program supports. Any of the four failing is a rejection, because once the external program changes layout it is better to halt than to keep reading fees and quotes at wrong offsets.


    require_keys_eq!(
        *pool_owner,
        allowed.program,
        crate::errors::FairError::DammNotAllowed
    );
    require!(
        pool_data.len() >= crate::constants::DAMM_POOL_MIN_LEN,
        crate::errors::FairError::CurveShapeMismatch
    );
    require!(
        pool_data[..8] == crate::constants::DAMM_POOL_DISC,
        crate::errors::FairError::CurveShapeMismatch
    );
    require_eq!(
        pool_data[crate::constants::DAMM_POOL_LAYOUT_VERSION_OFF],
        crate::constants::DAMM_POOL_LAYOUT_VERSION,
        crate::errors::FairError::CurveShapeMismatch
    );

    // The order of the two mints is not assumed here: the on-chain pool may be (this token, WSOL) or the reverse. The address is uniquely determined by (config, this token, WSOL), so the order offers no opening.

    let derive = |first: &Pubkey, second: &Pubkey| {
        Pubkey::find_program_address(
            &[
                crate::constants::DAMM_POOL_SEED,
                allowed.migration_config.as_ref(),
                first.as_ref(),
                second.as_ref(),
            ],
            &allowed.program,
        )
        .0
    };
    require!(
        derive(mint, &crate::constants::WSOL_MINT) == *pool
            || derive(&crate::constants::WSOL_MINT, mint) == *pool,
        crate::errors::FairError::CurveShapeMismatch
    );

    // The 0.5% rate after migration is stored on the pool, not on cp-amm's config. Both the offset and the expected value come from this whitelist record, so an external layout change only needs a new record instead of a bytecode change (version 0 hardcoded it here and halted as soon as the external side changed after renouncement). The value is read from the pool rather than from the config because the external program does have an update_pool_fees that changes the pool directly; we do not hold its operator right and cannot stop others from calling it, so the strongest protection available is to refuse further splitting the moment it changes.




    let fee_off = allowed.pool_cliff_fee_off as usize;
    require!(
        pool_data.len() >= fee_off + 8,
        crate::errors::FairError::CurveShapeMismatch
    );
    let mut fee_buf = [0u8; 8];
    fee_buf.copy_from_slice(&pool_data[fee_off..fee_off + 8]);
    require_eq!(
        u64::from_le_bytes(fee_buf),
        allowed.expected_pool_fee,
        crate::errors::FairError::DammFeeMismatch
    );

    Ok(())
}

/// The cp-amm Config used for migration must at the same time be the one registered in the whitelist, be owned by the DAMM program, have the right length and discriminator, and have pool_creator_authority equal to this pool's DBC program pool_authority.

///
/// All four equality and shape assertions are required: 1. config.key must equal AllowedDamm.migration_config, since checking only the owner would let any controlled config under cp-amm impersonate it and mainnet may have several configs with different authorities; 2. owner must equal damm_program, against same-address forgery; 3. discriminator and length, against non-Config accounts under cp-amm such as Pool or Position being taken as the config; 4. pool_creator_authority must equal the PDA of pool_authority under DBC, and only this one really proves that the config only lets the DBC program create pools. Checking merely that it is non-default only proves somebody controls it, and that somebody need not be DBC, so a third party could front-run pool creation with its own controlled config.







///
/// If the mainnet config still points that field at another program, for example after switching the DBC version, binding fails explicitly as DammConfigAuthorityMismatch instead of slipping through on non-default.

pub fn verify_damm_config_guarded(
    damm_program: &Pubkey,
    expected_config: &Pubkey,
    config_key: &Pubkey,
    config_owner: &Pubkey,
    config_data: &[u8],
    dbc_program: &Pubkey,
) -> Result<()> {
    use crate::errors::FairError;
    require_keys_eq!(*config_key, *expected_config, FairError::DammConfigMismatch);
    require_keys_eq!(*config_owner, *damm_program, FairError::DammNotAllowed);
    require!(
        config_data.len() >= crate::constants::DAMM_CONFIG_MIN_LEN,
        FairError::CurveShapeMismatch
    );
    require!(
        config_data[..8] == crate::constants::DAMM_CONFIG_DISC,
        FairError::CurveShapeMismatch
    );
    let off = crate::constants::DAMM_CONFIG_CREATOR_AUTH_OFF;
    let auth = pubkey_at(config_data, off)?;
    require!(auth != Pubkey::default(), FairError::DammConfigIsPublic);
    let (dbc_pool_authority, _) = Pubkey::find_program_address(
        &[crate::constants::DBC_POOL_AUTHORITY_SEED],
        dbc_program,
    );
    require_keys_eq!(
        auth,
        dbc_pool_authority,
        FairError::DammConfigAuthorityMismatch
    );
    Ok(())
}

/// cp-amm quote floor: compute a conservative lower bound for this swap's output from the pool account's internal state (sqrt_price and liquidity), then apply the slippage discount.

///
/// Why the constant product of the two vault token balances cannot be used: the vaults are ordinary token accounts that anyone can transfer into. A WSOL transfer into the quote vault in front lowers the computed floor, while a token transfer into the base vault raises it above market and normal orders get rejected. The pool account's sqrt_price and liquidity only change through real trades or liquidity adds and withdrawals, the latter needing the position NFT and the former needing real money to move the price, so cheap manipulation is closed off.




///
/// 128x128 into 256-bit unsigned multiplication, returning (hi, lo). Only u128 primitives are used, with no new dependency.
fn umul128(a: u128, b: u128) -> (u128, u128) {
    const M: u128 = u64::MAX as u128;
    let a0 = a & M;
    let a1 = a >> 64;
    let b0 = b & M;
    let b1 = b >> 64;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 64) + (p01 & M) + (p10 & M);
    let lo = (p00 & M) | (mid << 64);
    let hi = p11 + (p01 >> 64) + (p10 >> 64) + (mid >> 64);
    (hi, lo)
}

/// Floor division of 256 by 128 bits. Returns None when the quotient exceeds u128 or the divisor is zero, and callers turn that into an explicit error.
fn udiv256(hi: u128, lo: u128, d: u128) -> Option<u128> {
    if d == 0 || hi >= d {
        return None;
    }
    let mut rem = hi;
    let mut q: u128 = 0;
    for i in (0..128).rev() {
        let carry = rem >> 127;
        rem = (rem << 1) | ((lo >> i) & 1);
        q <<= 1;
        if carry == 1 || rem >= d {
            rem = rem.wrapping_sub(d);
            q |= 1;
        }
    }
    Some(q)
}

/// a * b / c with 256-bit intermediates. Overflow, division by zero and an out-of-range quotient all return None.
fn mul_div(a: u128, b: u128, c: u128) -> Option<u128> {
    let (hi, lo) = umul128(a, b);
    udiv256(hi, lo, c)
}

/// Closed form for a single-range swap output, the migrated pool being one full-range position: buying A with B gives out = delta_b * L / (L * sqrtP + delta_b) * 2^64 / sqrtP, implemented by first computing z = L * sqrtP / 2^64 and then out = (delta_b * L / (z + delta_b)) * 2^64 / sqrtP, with 256-bit intermediates throughout.


///
/// Why the official two-step getNextSqrtPriceFromInput, move the price and then take the difference, is not used: cp-amm's pure functions scale liquidity by the decimals ratio of the two mints, and in this pool that is FAIR with 6 decimals and WSOL with 9, so the official internal L is 10^3 smaller than the raw L in the pool account. Feeding the pool's raw L into the two-step method shrinks the price movement 1000 times: a 1 SOL delta becomes a single base unit and a 5 SOL delta rounds to 0, so the computed output is 0 and the contract would reject every normal order with PoolNotBound. This path was tried on 2026-12-11 and is recorded here so nobody aligns back to the two-step method. The closed form and the official single-range formula are the same algebraic expression, differing only in where rounding happens; measured against the official SDK quote including fees the gap is the 0.5% base fee plus the dynamic fee, 2.411% in total on the local migrated pool. The sixth review round quantified it: with only 300 bps the floor already equals 99.4% of the official tradeable amount, leaving 0.6% of headroom, so any move in fee or price would flip it into a permanent revert with the floor above the real tradeable amount. MAX_SLIPPAGE_BPS is therefore 600, leaving a buffer after the 2.411% fee gap. This function is still a floor, not a quoter: it is multiplied by 1 - slip_bps and then used as min_out, so an under-estimated fee only raises the estimate and rejects normal orders (fail-closed) rather than letting them through cheaply, while the correct order of fee first and then slippage needs an instruction-parameter change and is left for v1.1.












pub fn damm_pool_min_out(
    allowed: &crate::state::AllowedDamm,
    pool_data: &[u8],
    amount_in: u64,
    slip_bps: u64,
) -> Result<u64> {
    use crate::constants::{DAMM_POOL_LIQUIDITY_OFF, DAMM_POOL_SQRT_PRICE_OFF, WSOL_MINT};
    use crate::errors::FairError;

    let mint_a = pubkey_at(pool_data, allowed.pool_token_a_mint_off as usize)?;
    let mint_b = pubkey_at(pool_data, allowed.pool_token_b_mint_off as usize)?;
    let wsol_is_a = mint_a == WSOL_MINT;
    require!(wsol_is_a || mint_b == WSOL_MINT, FairError::PoolNotBound);

    let s = u128_at(pool_data, DAMM_POOL_SQRT_PRICE_OFF)?;
    let l = u128_at(pool_data, DAMM_POOL_LIQUIDITY_OFF)?;
    require!(s > 0 && l > 0 && amount_in > 0, FairError::PoolNotBound);

    let amt = amount_in as u128;
    let q64: u128 = 1u128 << 64;

    // Intermediates are 256-bit throughout (mul_div). Every overflow must fail explicitly; silently falling back to the marginal price would make the floor look computed while it has already left the real trading curve.

    let out: u128 = if wsol_is_a {
        // Sell A (SOL) for B: x = delta_a * sqrtP / 2^64; out = (delta_a * L / (L + x)) * sqrtP / 2^64
        let x = mul_div(amt, s, q64).ok_or(error!(FairError::MathOverflow))?;
        let denom = l.checked_add(x).ok_or(error!(FairError::MathOverflow))?;
        let scaled = mul_div(amt, l, denom).ok_or(error!(FairError::MathOverflow))?;
        mul_div(scaled, s, q64).ok_or(error!(FairError::MathOverflow))?
    } else {
        // Buy A with B (SOL): z = L * sqrtP / 2^64; out = (delta_b * L / (z + delta_b)) * 2^64 / sqrtP
        let z = mul_div(l, s, q64).ok_or(error!(FairError::MathOverflow))?;
        let denom = z.checked_add(amt).ok_or(error!(FairError::MathOverflow))?;
        let scaled = mul_div(amt, l, denom).ok_or(error!(FairError::MathOverflow))?;
        mul_div(scaled, q64, s).ok_or(error!(FairError::MathOverflow))?
    };

    require!(out > 0, FairError::PoolNotBound);
    let keep = 10_000u128.checked_sub(slip_bps as u128).ok_or(FairError::InvalidParameter)?;
    let floor = out.checked_mul(keep).ok_or(error!(FairError::MathOverflow))? / 10_000u128;
    u64::try_from(floor).map_err(|_| error!(FairError::MathOverflow))
}

/// Lamport transfer between accounts owned by this program. system_program::transfer cannot be used here, since that one is for system accounts.
pub fn move_lamports<'info>(
    from: &AccountInfo<'info>,
    to: &AccountInfo<'info>,
    amount: u64,
) -> Result<()> {
    if amount == 0 {
        return Ok(());
    }
    {
        let mut src = from.try_borrow_mut_lamports()?;
        let next = (*src)
            .checked_sub(amount)
            .ok_or(crate::errors::FairError::MathOverflow)?;
        **src = next;
    }
    {
        let mut dst = to.try_borrow_mut_lamports()?;
        let next = (*dst)
            .checked_add(amount)
            .ok_or(crate::errors::FairError::MathOverflow)?;
        **dst = next;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // These negative cases cannot be produced on-chain: the allowed_damm PDA is determined by (program, config) and the local validator only clones one cp-amm Config, so a case that changes dbcProgram hits System account already in use before reaching the authority comparison. Constructed 328-byte Config buffers are fed in directly instead, pinning each of the four equality and shape assertions.



    const DAMM: Pubkey = Pubkey::new_from_array([7u8; 32]);
    const DBC: Pubkey = Pubkey::new_from_array([9u8; 32]);
    const CFG: Pubkey = Pubkey::new_from_array([3u8; 32]);

    fn cfg_buf(authority: Pubkey, disc: [u8; 8], len: usize) -> Vec<u8> {
        let mut v = vec![0u8; len];
        v[..8].copy_from_slice(&disc);
        v[crate::constants::DAMM_CONFIG_CREATOR_AUTH_OFF
            ..crate::constants::DAMM_CONFIG_CREATOR_AUTH_OFF + 32]
            .copy_from_slice(authority.as_ref());
        v
    }

    fn dbc_authority() -> Pubkey {
        Pubkey::find_program_address(&[crate::constants::DBC_POOL_AUTHORITY_SEED], &DBC).0
    }

    fn err_name<T: std::fmt::Debug>(r: Result<T>) -> String {
        format!("{:?}", r.err().expect("必须失败"))
    }

    #[test]
    fn damm_config_authority_must_be_dbc() {
        // Controlled but not DBC: the authority is a random non-default address and the call must fail with 6048
        let buf = cfg_buf(Pubkey::new_from_array([5u8; 32]), crate::constants::DAMM_CONFIG_DISC, 328);
        let e = err_name(verify_damm_config_guarded(&DAMM, &CFG, &CFG, &DAMM, &buf, &DBC));
        assert!(e.contains("DammConfigAuthorityMismatch"), "{e}");
    }

    #[test]
    fn damm_config_must_be_the_registered_one() {
        let buf = cfg_buf(dbc_authority(), crate::constants::DAMM_CONFIG_DISC, 328);
        let other = Pubkey::new_from_array([4u8; 32]);
        let e = err_name(verify_damm_config_guarded(&DAMM, &other, &CFG, &DAMM, &buf, &DBC));
        assert!(e.contains("DammConfigMismatch"), "{e}");
    }

    #[test]
    fn damm_config_disc_must_match() {
        let buf = cfg_buf(dbc_authority(), [0u8; 8], 328);
        let e = err_name(verify_damm_config_guarded(&DAMM, &CFG, &CFG, &DAMM, &buf, &DBC));
        assert!(e.contains("CurveShapeMismatch"), "{e}");
    }

    #[test]
    fn damm_config_public_authority_is_rejected() {
        let buf = cfg_buf(Pubkey::default(), crate::constants::DAMM_CONFIG_DISC, 328);
        let e = err_name(verify_damm_config_guarded(&DAMM, &CFG, &CFG, &DAMM, &buf, &DBC));
        assert!(e.contains("DammConfigIsPublic"), "{e}");
    }

    #[test]
    fn damm_config_happy_path_passes() {
        let buf = cfg_buf(dbc_authority(), crate::constants::DAMM_CONFIG_DISC, 328);
        assert!(verify_damm_config_guarded(&DAMM, &CFG, &CFG, &DAMM, &buf, &DBC).is_ok());
    }
}
