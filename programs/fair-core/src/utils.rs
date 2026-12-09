//! 自拼 CPI 与字节读取工具。不引入任何第三方 SDK。

use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::invoke_signed;

/// Token / Token-2022 基础指令编号：0..=24 与 SPL Token 保持一致。
pub const IX_SET_AUTHORITY: u8 = 6;
pub const IX_MINT_TO: u8 = 7;

/// AuthorityType::MintTokens
pub const AUTH_MINT_TOKENS: u8 = 0;
/// AuthorityType::FreezeAccount
pub const AUTH_FREEZE_ACCOUNT: u8 = 1;

pub fn ix_mint_to_data(amount: u64) -> Vec<u8> {
    let mut data = Vec::with_capacity(9);
    data.push(IX_MINT_TO);
    data.extend_from_slice(&amount.to_le_bytes());
    data
}

pub fn ix_set_authority_none_data(authority_type: u8) -> Vec<u8> {
    // discriminator + authority_type + Option::None
    vec![IX_SET_AUTHORITY, authority_type, 0]
}

/// 铸币。authority 为 PDA，需签名种子。
pub fn mint_to_signed<'info>(
    token_program: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    to: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    amount: u64,
    signer_seeds: &[&[&[u8]]],
) -> Result<()> {
    let ix = Instruction {
        program_id: *token_program.key,
        accounts: vec![
            AccountMeta::new(*mint.key, false),
            AccountMeta::new(*to.key, false),
            AccountMeta::new_readonly(*authority.key, true),
        ],
        data: ix_mint_to_data(amount),
    };
    let infos = [mint.clone(), to.clone(), authority.clone(), token_program.clone()];
    invoke_signed(&ix, &infos, signer_seeds)?;
    Ok(())
}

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

/// 弃权。authority 为 PDA，需签名种子。
pub fn set_authority_none_signed<'info>(
    token_program: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    authority_type: u8,
    signer_seeds: &[&[&[u8]]],
) -> Result<()> {
    let ix = Instruction {
        program_id: *token_program.key,
        accounts: vec![
            AccountMeta::new(*mint.key, false),
            AccountMeta::new_readonly(*authority.key, true),
        ],
        data: ix_set_authority_none_data(authority_type),
    };
    let infos = [mint.clone(), authority.clone(), token_program.clone()];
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
