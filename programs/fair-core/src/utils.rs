//! 自拼 CPI 与字节读取工具。不引入任何第三方 SDK。

use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::invoke_signed;

/// 代币转账（Token / Token-2022 指令 3）。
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

/// 销毁（Token 指令 8）：真正减少流通量，需要持有者签名。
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

/// 关闭代币账户并把租金 lamports 退到指定账户（Token 指令 9）。也是 wSOL 的解包方式。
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

/// 从任意账户 data 的 off 处读一个 Pubkey。
pub fn pubkey_at(data: &[u8], off: usize) -> Result<Pubkey> {
    require!(data.len() >= off + 32, crate::errors::FairError::CurveShapeMismatch);
    let mut buf = [0u8; 32];
    buf.copy_from_slice(&data[off..off + 32]);
    Ok(Pubkey::new_from_array(buf))
}

/// 从任意账户 data 的 off 处读一个小端 u64。
pub fn u64_at(data: &[u8], off: usize) -> Result<u64> {
    require!(data.len() >= off + 8, crate::errors::FairError::CurveShapeMismatch);
    let mut buf = [0u8; 8];
    buf.copy_from_slice(&data[off..off + 8]);
    Ok(u64::from_le_bytes(buf))
}

/// 从任意账户 data 的 off 处读一个小端 u128。
pub fn u128_at(data: &[u8], off: usize) -> Result<u128> {
    require!(data.len() >= off + 16, crate::errors::FairError::CurveShapeMismatch);
    let mut buf = [0u8; 16];
    buf.copy_from_slice(&data[off..off + 16]);
    Ok(u128::from_le_bytes(buf))
}

/// 按 bps 切分，余数全部落到最后一个分片，保证合计恒等于入参。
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

/// DAMM 池必须正好是「这条白名单记录的 `migration_config` 派生出来的那一个」。
///
/// 只校验 `active` + `program` 是不够的：改成「一个 program 下多条 config 记录」之后，
/// 随便传一条已登记记录都能通过，等于把校验退化成「本程序登记过某个 config」。
/// 这里用传入记录自己的 config 现场派生，位数不够就报错，与 `bind_pool` 同一套规则。
pub fn verify_damm_pool(
    allowed: &crate::state::AllowedDamm,
    pool_owner: &Pubkey,
    mint: &Pubkey,
    pool: &Pubkey,
    pool_data: &[u8],
) -> Result<()> {
    // 账户身份先在字节层钉死：owner 必须是这条记录登记的外部程序，
    // 判别子必须是 account:Pool，长度必须覆盖当前布局，版本必须是本程序支持的那一版。
    // 四项任一不符即拒——外部程序换布局后宁可停摆，也不能按错位偏移继续读费率和报价。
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

    // 两个 mint 的先后不在本程序里假设：链上池可能是 (本币, WSOL)，也可能反过来。
    // 地址由 (config, 本币, WSOL) 唯一确定，顺序不给出任何可乘之机。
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

    // 迁移后 0.5% 的费率写在「池」上（不是 cp-amm 的 config）。
    // 偏移与真值都来自这张白名单记录：外部程序一旦换布局，新增一条记录即可适配，
    // 不需要改字节码（版本0 就是写死在这里，弃权后外部一变就停摆）。
    // 读的是池上的真值而不是 config：外部程序里确实有一条 `update_pool_fees` 能直接改池，
    // 我们没有它的 operator 权、也拦不住别人改，能做的最强保护是「一旦变了就拒绝继续分账」。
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

/// 迁移用的 cp-amm `Config` 必须**同时**是白名单登记的那一张、归 DAMM 程序所有、
/// 长度与判别子正确、且 `pool_creator_authority` 等于本池 DBC 程序的 `pool_authority`。
///
/// 四个等值/形状断言缺一不可：
/// 1. `config.key == AllowedDamm.migration_config`：只查 owner 时，cp-amm 名下任何一张
///    受控 config 都能冒充（主网可能有多个 config，权限人不同）；
/// 2. `owner == damm_program`：防同地址伪造；
/// 3. 判别子 + 长度：防 cp-amm 名下非 Config 账户（如 Pool、Position）被当成配置；
/// 4. `pool_creator_authority == PDA(["pool_authority"], DBC)`：这一条才真正证明
///    「该 config 只允许 DBC 程序建池」。只验「非默认地址」证明的是「有人控着」，
///    控的人可以不是 DBC——第三方能用自己的受控 config 抢建池。
///
/// 若主网 config 的该字段仍指向别的程序（例如换了 DBC 版本），绑池会明确失败为
/// `DammConfigAuthorityMismatch`，而不是靠「非默认」蒙过去。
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

/// cp-amm 报价地板：按**池账户内部状态**（sqrt_price + liquidity）算这笔换出量的
/// 保守下限，再打滑点折扣。
///
/// 为什么不能用两个 vault 的代币余额做恒定乘积：vault 是普通代币账户，任何人
/// 都能往里转币。前置一笔 WSOL 转进 quote vault 就能把算出来的地板压低，
/// 前置一笔本币转进 base vault 又能把地板抬到市价之上（正常单被拒）。
/// 池账户里的 `sqrt_price` / `liquidity` 只能通过真实成交或加撤流动性改变，
/// 后者需要 position NFT，前者要真金白银把价格推走，低成本操纵这条路被堵住。
///
/// 128×128 → 256 位无符号乘法，返回 `(hi, lo)`。只用 `u128` 基础运算，不引入新依赖。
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

/// 256 / 128 向下取整。商超出 `u128` 或除数为零时返回 `None`（调用方转成显式错误）。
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

/// `a * b / c`，中间量走 256 位。溢出、除零、商超界一律返回 `None`。
fn mul_div(a: u128, b: u128, c: u128) -> Option<u128> {
    let (hi, lo) = umul128(a, b);
    udiv256(hi, lo, c)
}

/// 单区间（迁移池是全区间单一 position）恒定乘积换出量的闭式解：
///   买 A 用 B：`out = Δb·L / (L·√P + Δb) · 2^64/√P`，实现上先算 `z = L·√P/2^64`，
///   再 `out = (Δb·L/(z+Δb))·2^64/√P`，全程 256 位中间量。
///
/// 为什么不按官方 `getNextSqrtPriceFromInput` 的「先推价、再算差」两步写：
/// cp-amm 的纯函数把流动性按**两个 mint 的小数位比例**缩放过（本池 FAIR 6 位、WSOL 9 位，
/// 官方内部 L 比池账户里的原始 L 小 10^3）。直接把池里的原始 L 喂给两步法，价格推进会被
/// 缩小 1000 倍：1 SOL 的 Δs 只有 1 个最小单位、5 SOL 的 Δs 直接取整成 0，算出来的
/// 换出量是 0 —— 合约会以 `PoolNotBound` 拒掉所有正常单。2026-12-11 试过这条路，
/// 在这里记一笔，避免以后有人再「对齐」回两步法。
/// 闭式解与官方单区间公式是同一代数式，差别只在取整点；实测与官方 SDK 含费报价的
/// 差距 = 基础费 0.5% + 动态费（本地迁移池实测合计 2.411%）。第六轮复核定量算过：
/// 只留 300 bps 时，地板已占官方可成交量的 99.4%，仅剩 0.6% 余量，费率或价格一动
/// 就会翻转成「地板高于真实可成交量」的永久 revert。因此 `MAX_SLIPPAGE_BPS` 取 600，
/// 让 2.411% 费差之后仍有缓冲。本函数仍是**地板**而不是报价器：乘 `1 - slip_bps`
/// 之后才作为 `min_out`，费率漏算只会抬高估算、让正常单被拒（fail-closed），
/// 不会低价放行；正解（先扣费再打滑点）需要改指令参数，留给 v1.1。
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

    // 中间量全程 256 位（`mul_div`）。任何一步溢出都必须显式失败：
    // 静默退回边际价会让地板「看起来算出来了」，实际已脱离真实成交曲线。
    let out: u128 = if wsol_is_a {
        // 卖 A（SOL）换 B：x = Δa·√P/2^64；out = (Δa·L/(L+x))·√P/2^64
        let x = mul_div(amt, s, q64).ok_or(error!(FairError::MathOverflow))?;
        let denom = l.checked_add(x).ok_or(error!(FairError::MathOverflow))?;
        let scaled = mul_div(amt, l, denom).ok_or(error!(FairError::MathOverflow))?;
        mul_div(scaled, s, q64).ok_or(error!(FairError::MathOverflow))?
    } else {
        // 用 B（SOL）买 A：z = L·√P/2^64；out = (Δb·L/(z+Δb))·2^64/√P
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

/// 程序自有账户之间的 lamport 划转。不能走 system_program::transfer（那是系统账户专用）。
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

    // 这些负例在链上造不出来：`allowed_damm` 的 PDA 由 (program, config) 决定，
    // 本地只克隆到 cp-amm 的一张 Config，换 dbcProgram 的用例会先撞
    // System「account already in use」，走不到 authority 比较。这里直接喂构造的
    // 328 字节 Config 缓冲，把四个等值/形状断言逐个钉死。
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
        // 受控但不是 DBC：authority 是一个随机地址（非默认），必须失败在 6048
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
