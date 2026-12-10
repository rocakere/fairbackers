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
    mint: &Pubkey,
    pool: &Pubkey,
    pool_data: &[u8],
) -> Result<()> {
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

/// cp-amm 报价地板：按**池账户内部状态**（sqrt_price + liquidity）算这笔换出量的
/// 保守下限，再打滑点折扣。
///
/// 为什么不能用两个 vault 的代币余额做恒定乘积：vault 是普通代币账户，任何人
/// 都能往里转币。前置一笔 WSOL 转进 quote vault 就能把算出来的地板压低，
/// 前置一笔本币转进 base vault 又能把地板抬到市价之上（正常单被拒）。
/// 池账户里的 `sqrt_price` / `liquidity` 只能通过真实成交或加撤流动性改变，
/// 后者需要 position NFT，前者要真金白银把价格推走，低成本操纵这条路被堵住。
///
/// 单区间（迁移池是全区间单一 position）恒定乘积的换出量：
///   卖 A 换 B：`out = Δa·L·P / (L + Δa·√P)`
///   买 A 用 B：`out = Δb·L / (√P·(L·√P + Δb))`
/// 其中 `P = s² / 2^128`，`s` 是 Q64.64 的 sqrt_price。两式都拆成
/// 「先除后乘」的形式，中间量都在 u128 内；极端流动性下溢出的分支退回
/// 边际价估算（对地板而言是偏松的上界，误差被滑点折扣兜住，不会让正常单失败）。
///
/// 这里**故意不建模手续费**（cp-amm v2 的费是基础费加随波动变化的动态费，合约侧
/// 算不动）。漏费只会让估算的换出量偏高 → 地板偏高，方向是 fail-closed：最坏情况
/// 是文件资产单在剧烈波动时被拦下，绝不会按低于真实价的价格放行。
/// 实测（本地迁移池，5 SOL）：估算量比 SDK 报价高约 2.5%，落地下板约等于真实成交
/// 量的 92%，正好卡在「严格低于真实量」与「高于官方 10% 滑点口径」之间。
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

    // 单区间精确解；返回 None 表示中间量溢出，交给边际价兜底。
    let exact: Option<u128> = if wsol_is_a {
        // 卖 A（SOL）换 B：x = Δa·√P；out = (Δa·L/(L+x))·√P
        amt.checked_mul(s)
            .and_then(|v| v.checked_shr(64))
            .and_then(|x| l.checked_add(x).map(|d| (d, x)))
            .and_then(|(denom, _)| amt.checked_mul(l).map(|n| (n, denom)))
            .and_then(|(num, denom)| num.checked_div(denom))
            .and_then(|scaled| scaled.checked_mul(s))
            .map(|v| v >> 64)
    } else {
        // 用 B（SOL）买 A：z = L·√P；out = (Δb·L/(z+Δb))·2^64/√P
        l.checked_mul(s)
            .and_then(|v| v.checked_shr(64))
            .and_then(|z| z.checked_add(amt))
            .and_then(|denom| amt.checked_mul(l).map(|n| (n, denom)))
            .and_then(|(num, denom)| num.checked_div(denom))
            .and_then(|scaled| scaled.checked_mul(q64))
            .and_then(|v| v.checked_div(s))
    };

    let out = match exact {
        Some(v) if v > 0 => v,
        // 边际价兜底：P = s²/2^128（对地板是偏松的上界，由滑点折扣兜住）
        _ => {
            let marginal = if wsol_is_a {
                amt.checked_mul(s)
                    .and_then(|t| t.checked_shr(64))
                    .and_then(|t| t.checked_mul(s))
                    .map(|t| t >> 64)
            } else {
                amt.checked_mul(q64)
                    .and_then(|u| u.checked_div(s))
                    .and_then(|u| u.checked_mul(q64))
                    .and_then(|u| u.checked_div(s))
            };
            marginal.ok_or(error!(FairError::MathOverflow))?
        }
    };

    require!(out > 0, FairError::PoolNotBound);
    let keep = 10_000u128.checked_sub(slip_bps as u128).ok_or(FairError::InvalidParameter)?;
    let floor = out.checked_mul(keep).ok_or(FairError::MathOverflow)? / 10_000u128;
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
