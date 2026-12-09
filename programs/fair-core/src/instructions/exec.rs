//! 自拼的 AMM 指令。判别子与账户顺序全部对齐外部程序本身，
//! 程序里不出现任何外部地址：目标程序一律从白名单账户来。

use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::invoke_signed;
use anchor_spl::associated_token::{get_associated_token_address_with_program_id, AssociatedToken};
use anchor_spl::token_interface::{Mint, TokenAccount, TokenInterface};

use crate::constants::*;
use crate::errors::FairError;
use crate::instructions::fees::ensure_ata;
use crate::state::{AllowedDamm, Config, TokenConfig};
use crate::utils::{burn_signed, close_account_signed, move_lamports};

// ---------- 外部程序指令判别子（来自其公开发布的客户端） ----------
pub const SWAP_DISC: [u8; 8] = [248, 198, 158, 145, 225, 117, 135, 200];
pub const ADD_LIQUIDITY_DISC: [u8; 8] = [181, 157, 89, 67, 143, 182, 52, 72];
pub const CREATE_POSITION_DISC: [u8; 8] = [48, 215, 197, 153, 96, 203, 180, 133];
pub const PERMANENT_LOCK_DISC: [u8; 8] = [165, 176, 125, 6, 231, 171, 186, 213];
pub const CLAIM_POSITION_FEE_DISC: [u8; 8] = [180, 38, 154, 17, 133, 33, 162, 211];

const IX_SYNC_NATIVE: u8 = 17;

fn rix(program: Pubkey, data: Vec<u8>, accounts: Vec<AccountMeta>) -> Instruction {
    Instruction {
        program_id: program,
        accounts,
        data,
    }
}

fn swap_ix(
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
    data.extend_from_slice(&SWAP_DISC);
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
            // referral_token_account：不接推荐人时用程序 ID 占位（cp-amm 的 None 约定）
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

/// 从池子两个金库的原始账户数据里读 (mint, amount)。
/// 按 SPL/Token-2022 基础布局：0..32 mint、64..72 amount（u64 LE）。
fn vault_mint_and_amount(vault: &UncheckedAccount) -> Result<(Pubkey, u64)> {
    let data = vault.try_borrow_data()?;
    require!(data.len() >= WSOL_ACCOUNT_LEN, FairError::InvalidParameter);
    let mut mint = [0u8; 32];
    mint.copy_from_slice(&data[0..32]);
    let mut amt = [0u8; 8];
    amt.copy_from_slice(&data[64..72]);
    Ok((Pubkey::new_from_array(mint), u64::from_le_bytes(amt)))
}

/// 金库出钱时的链上滑点地板：不信任调用方传入的 min_out。
/// 用池子当前两个金库的真实余额算恒定乘积的理论输出，再打 `MAX_SLIPPAGE_BPS` 折扣。
fn onchain_min_out(
    vault_a: &UncheckedAccount,
    vault_b: &UncheckedAccount,
    amount_in: u64,
    slip_bps: u64,
) -> Result<u64> {
    let (mint_a, amt_a) = vault_mint_and_amount(vault_a)?;
    let (mint_b, amt_b) = vault_mint_and_amount(vault_b)?;
    let (sol_res, token_res) = if mint_a == WSOL_MINT {
        (amt_a, amt_b)
    } else if mint_b == WSOL_MINT {
        (amt_b, amt_a)
    } else {
        return err!(FairError::PoolNotBound);
    };
    require!(sol_res > 0 && token_res > 0 && amount_in > 0, FairError::InvalidParameter);
    let theory = (token_res as u128)
        .checked_mul(amount_in as u128)
        .ok_or(FairError::MathOverflow)?
        / ((sol_res as u128) + (amount_in as u128));
    let floor = theory * (10_000u128 - slip_bps as u128) / 10_000u128;
    u64::try_from(floor).map_err(|_| error!(FairError::MathOverflow))
}

// ---------------------------------------------------------------- 回购销毁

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

    /// CHECK: 销毁金库（SOL 来源）
    #[account(mut, seeds = [BURN_VAULT_SEED], bump, address = config.burn_vault @ FairError::VaultMismatch)]
    pub burn_vault: UncheckedAccount<'info>,

    #[account(mut, address = config.mother_mint @ FairError::MotherMintMissing)]
    pub mother_mint: InterfaceAccount<'info, Mint>,

    /// CHECK: WSOL mint 常量
    #[account(address = WSOL_MINT)]
    pub wsol_mint: UncheckedAccount<'info>,

    #[account(
        mut,
        constraint = pair_ata.mint == mother_mint.key() @ FairError::InvalidParameter,
        constraint = pair_ata.owner == config.key() @ FairError::InvalidParameter
    )]
    pub pair_ata: InterfaceAccount<'info, TokenAccount>,

    /// CHECK: 母币自己的 WSOL ATA（owner = 母币的 token_config），用它做解包通道。
    /// 曾经这里是 config 名下全平台共用的那一个 ATA —— 任何人预置余额进去，
    /// 别的币领池费时 close 就整包卷走了。现在每个币一个账户，谁也借不到谁的道。
    #[account(mut)]
    pub wsol_ata: UncheckedAccount<'info>,

    #[account(seeds = [ALLOWED_DAMM_SEED, damm_program.key().as_ref()], bump = allowed_damm.bump)]
    pub allowed_damm: Account<'info, AllowedDamm>,

    /// CHECK: 外部 AMM 程序
    pub damm_program: UncheckedAccount<'info>,
    /// CHECK: 池
    #[account(mut)]
    pub pool: UncheckedAccount<'info>,
    /// CHECK: 池权限
    pub pool_authority: UncheckedAccount<'info>,
    /// CHECK: 池金库 a
    #[account(mut)]
    pub token_a_vault: UncheckedAccount<'info>,
    /// CHECK: 池金库 b
    #[account(mut)]
    pub token_b_vault: UncheckedAccount<'info>,
    /// CHECK: 事件权限
    pub event_authority: UncheckedAccount<'info>,

    pub token_a_program: Interface<'info, TokenInterface>,
    pub token_b_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
    /// CHECK: 本次调用者。WSOL 通道的押金必须由一个「system 程序名下的签名者」先垫，
    /// 因为 ATA 程序建户时走的是 system transfer，程序自己的 PDA 当 payer 会被拒
    /// （invalid program argument）。垫出去多少，本笔结束前原额退回，净账仍是 0。
    #[account(mut)]
    pub payer: Signer<'info>,
}

pub fn burn_buyback(ctx: Context<BurnBuyback>, min_fair_out: u64) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    require!(min_fair_out > 0, FairError::InvalidParameter);

    let a = &ctx.accounts.allowed_damm;
    require!(a.active, FairError::DammNotAllowed);
    require_keys_eq!(
        ctx.accounts.damm_program.key(),
        a.program,
        FairError::DammNotAllowed
    );
    require!(
        ctx.accounts.pool.key() == ctx.accounts.token_config.pool,
        FairError::PoolNotBound
    );

    // WSOL 解包通道必须是这枚母币自己的 ATA：地址由 (token_config, WSOL) 唯一确定，
    // 任何人塞不进第二个账户。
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

    // 先补建通道，再读余额：租金由本次调用者垫（PDA 垫不了，见 struct 注释），
    // 关账把这笔租金退回金库、本笔结束前再原额退给调用者，净账为 0。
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

    // 金库不能一次清空：PDA 余额归零会被运行时回收，下一次由 system transfer 补钱进来时
    // 账户会变成 system 名下，本程序就再也签不动它了。留够 0 字节的免租底线。
    let vault = ctx.accounts.burn_vault.to_account_info();
    let rent_min = Rent::get()?.minimum_balance(0);
    let amount = vault.lamports().saturating_sub(rent_min);
    require!(
        amount > AUTO_EXEC_MIN_LAMPORTS,
        FairError::BelowThreshold
    );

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

    // 滑点地板：链上按池子实时储备自算，调用方传的值只能加严、不能放宽。
    let min_out = onchain_min_out(
        &ctx.accounts.token_a_vault,
        &ctx.accounts.token_b_vault,
        amount,
        MAX_SLIPPAGE_BPS,
    )?
    .max(min_fair_out);
    require!(min_out > 0, FairError::InvalidParameter);

    // 2. wSOL → 母币，直接进 config 的母币 ATA
    //    通道账户归 token_config，DAMM 的 swap 又会把「payer」当成输入账户的 authority，
    //    所以这里的 payer 必须是 token_config（不是 config），并且真的要给它签。
    let tc_key = ctx.accounts.token_config.key();
    let mint_key = ctx.accounts.mother_mint.key();
    let tc_seeds: &[&[u8]] = &[TOKEN_CONFIG_SEED, mint_key.as_ref(), &[ctx.accounts.token_config.bump]];
    let before = ctx.accounts.pair_ata.amount;
    invoke_signed(
        &swap_ix(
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

    // 3. 真销毁：Token 指令 8，供应量真的减掉
    burn_signed(
        &ctx.accounts.token_a_program.to_account_info(),
        &ctx.accounts.pair_ata.to_account_info(),
        &ctx.accounts.mother_mint.to_account_info(),
        &ctx.accounts.config.to_account_info(),
        bought,
        &[&[CONFIG_SEED, &[ctx.accounts.config.bump]]],
    )?;

    // 4. 通道收尾：关账把剩余租金退回 burn_vault，账户不留在链上等下一次。
    //    换出是「全额进、全额出」，这里正常情况下只剩租金；关账同时把万一的零头解包回金库。
    close_account_signed(
        &ctx.accounts.token_b_program.to_account_info(),
        &ctx.accounts.wsol_ata.to_account_info(),
        &ctx.accounts.burn_vault.to_account_info(),
        &ctx.accounts.token_config.to_account_info(),
        &[tc_seeds],
    )?;
    // 把调用者垫的押金原额退回（关账已把那份租金送回金库，一进一出净账为 0）。
    // 金库是 system 名下的账户（由普通转账建出来），只能走 system transfer；直接改 lamports
    // 会被运行时判成 "instruction spent from the balance of an account it does not own"。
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

// ---------------------------------------------------------------- 自动加池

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

    /// CHECK: 加池金库（SOL 来源）
    #[account(mut, seeds = [LIQ_VAULT_SEED], bump, address = config.liq_vault @ FairError::VaultMismatch)]
    pub liq_vault: UncheckedAccount<'info>,

    #[account(mut, address = config.mother_mint @ FairError::MotherMintMissing)]
    pub fair_mint: InterfaceAccount<'info, Mint>,

    /// CHECK: WSOL mint 常量
    #[account(address = WSOL_MINT)]
    pub wsol_mint: UncheckedAccount<'info>,

    /// CHECK: 母币自己的 WSOL ATA（owner = 母币的 token_config）。理由同 burn_buyback：
    /// 全平台共用一个 config 名下的 ATA 时，任何别的币领池费都能把这里剩下的配对预算卷走。
    #[account(mut)]
    pub wsol_ata: UncheckedAccount<'info>,

    #[account(
        mut,
        constraint = pair_ata.mint == fair_mint.key() @ FairError::InvalidParameter,
        constraint = pair_ata.owner == config.key() @ FairError::InvalidParameter
    )]
    pub pair_ata: InterfaceAccount<'info, TokenAccount>,

    #[account(seeds = [ALLOWED_DAMM_SEED, damm_program.key().as_ref()], bump = allowed_damm.bump)]
    pub allowed_damm: Account<'info, AllowedDamm>,

    /// CHECK: 外部 AMM 程序
    pub damm_program: UncheckedAccount<'info>,
    /// CHECK: 池
    #[account(mut)]
    pub pool: UncheckedAccount<'info>,
    /// CHECK: 池权限
    pub pool_authority: UncheckedAccount<'info>,
    /// CHECK: 池金库 a
    #[account(mut)]
    pub token_a_vault: UncheckedAccount<'info>,
    /// CHECK: 池金库 b
    #[account(mut)]
    pub token_b_vault: UncheckedAccount<'info>,
    /// CHECK: 事件权限
    pub event_authority: UncheckedAccount<'info>,

    /// CHECK: position
    #[account(mut)]
    pub position: UncheckedAccount<'info>,
    /// CHECK: position NFT 账户
    #[account(mut)]
    pub position_nft_account: UncheckedAccount<'info>,
    /// CHECK: 新建 position 时必须是本笔新铸的 mint 且作为签名者；加到已有 position 时只作占位、不签名。
    #[account(mut)]
    pub position_nft_mint: UncheckedAccount<'info>,
    #[account(mut)]
    pub payer: Signer<'info>,

    /// CHECK: NFT 用的代币程序（SPL Token，不是 Token-2022）
    pub nft_token_program: UncheckedAccount<'info>,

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
    // 档位写死：一次就是 5 SOL（2.5 买 FAIR + 2.5 直接配对），没有上下限、没有中间值。
    // 之前只校验 `> 5 SOL`，调用方传 5.000000001 SOL 也能过——档位一破，
    // 「每满一档加一次」的金库口径就失效了，所以这里是等值检查。
    require!(
        sol_amount == AUTO_EXEC_MIN_LAMPORTS,
        FairError::InvalidParameter
    );
    require!(
        ctx.accounts.liq_vault.lamports() >= sol_amount,
        FairError::InsufficientVaultBalance
    );
    // 金库要「攒够一档还多出一点」才动手，免得把金库刚好清空到 0（账户会被回收）。
    require!(
        ctx.accounts.liq_vault.lamports() > AUTO_EXEC_MIN_LAMPORTS,
        FairError::BelowThreshold
    );

    let a = &ctx.accounts.allowed_damm;
    require!(a.active, FairError::DammNotAllowed);
    require_keys_eq!(
        ctx.accounts.damm_program.key(),
        a.program,
        FairError::DammNotAllowed
    );
    require!(
        ctx.accounts.pool.key() == ctx.accounts.token_config.pool,
        FairError::PoolNotBound
    );

    // WSOL 通道：这一条指令里「建 → 买 → 配对 → 关」全在一笔内完成，通道不会跨账户留在链上，
    // 所以它按 config 派生（DAMM 的 add_liquidity 只认一个 payer，而配对侧 pair_ata 与
    // position NFT 都归 config，通道只能跟 config 同主）。
    // 领取池费/回购销毁那两处是跨指令长期存在的通道，才必须按各自 token_config 隔离。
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

    // 通道不存在就先建出来：押金由本次调用者垫（PDA 垫不了），关账时这笔租金回到金库、
    // 本笔结束前再原额退给调用者，净账为 0。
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
    // 建通道的租金是从 liq_vault 出的，出完再确认还剩得下这一档 5 SOL。
    require!(
        ctx.accounts.liq_vault.lamports() >= sol_amount,
        FairError::InsufficientVaultBalance
    );

    let buy_part = sol_amount / 2;
    let keep_part = sol_amount.saturating_sub(buy_part);
    require!(buy_part > 0 && keep_part > 0, FairError::InvalidParameter);

    // 买这一半同样用地板：链上自算，调用方给的 min_fair_out 只能加严。
    let min_out = onchain_min_out(
        &ctx.accounts.token_a_vault,
        &ctx.accounts.token_b_vault,
        buy_part,
        MAX_SLIPPAGE_BPS,
    )?
    .max(min_fair_out);
    require!(min_out > 0, FairError::InvalidParameter);

    // 1. 买一半：SOL → wSOL → 母币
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

    // 2. 存一半：SOL → wSOL，留在账户里做配对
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

    // 3. 新 position + 加流动性 + 永久锁
    let need_new = ctx.accounts.token_config.position == Pubkey::default();
    // 新建 position 时 NFT mint 必须由调用方现铸并签名；加到已有 position 时它只是占位。
    require!(
        !need_new || ctx.accounts.position_nft_mint.is_signer,
        FairError::InvalidParameter
    );
    if !need_new {
        // 复用仓必须是白名单里绑定的那一个。不比对的话，调用方塞一个自己的仓进来，
        // 这 5 SOL 就加进了别人的仓，永久锁还锁在别人的仓上——金库的钱直接变礼送。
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
    }
    if need_new {
        let mut data = Vec::with_capacity(8);
        data.extend_from_slice(&CREATE_POSITION_DISC);
        invoke_signed(
            &rix(
                ctx.accounts.damm_program.key(),
                data,
                vec![
                    AccountMeta::new_readonly(ctx.accounts.config.key(), false),
                    AccountMeta::new(ctx.accounts.position_nft_mint.key(), true),
                    AccountMeta::new(ctx.accounts.position_nft_account.key(), false),
                    AccountMeta::new(ctx.accounts.pool.key(), false),
                    AccountMeta::new(ctx.accounts.position.key(), false),
                    AccountMeta::new_readonly(ctx.accounts.pool_authority.key(), false),
                    AccountMeta::new(ctx.accounts.payer.key(), true),
                    AccountMeta::new_readonly(ctx.accounts.nft_token_program.key(), false),
                    AccountMeta::new_readonly(anchor_lang::system_program::ID, false),
                    AccountMeta::new_readonly(ctx.accounts.event_authority.key(), false),
                    AccountMeta::new_readonly(ctx.accounts.damm_program.key(), false),
                ],
            ),
            &[
                ctx.accounts.payer.to_account_info(),
                ctx.accounts.config.to_account_info(),
                ctx.accounts.position_nft_mint.to_account_info(),
                ctx.accounts.position_nft_account.to_account_info(),
                ctx.accounts.pool.to_account_info(),
                ctx.accounts.position.to_account_info(),
                ctx.accounts.pool_authority.to_account_info(),
                ctx.accounts.nft_token_program.to_account_info(),
                ctx.accounts.system_program.to_account_info(),
                ctx.accounts.event_authority.to_account_info(),
                ctx.accounts.damm_program.to_account_info(),
            ],
            signer,
        )?;
    }

    let mut data = Vec::with_capacity(8 + 16 + 8 + 8);
    data.extend_from_slice(&ADD_LIQUIDITY_DISC);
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

    // 永久锁：新建 position 锁首笔，后续每次加池也把新增部分锁进去，
    // 保证 liq_vault 加进来的流动性永远不回到任何人手里。
    {
        let mut data = Vec::with_capacity(8 + 16);
        data.extend_from_slice(&PERMANENT_LOCK_DISC);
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

        let tc = &mut ctx.accounts.token_config;
        if need_new {
            tc.position = ctx.accounts.position.key();
            tc.position_nft = ctx.accounts.position_nft_mint.key();
        }
    }

    // 4. 通道收尾：没用完的配对预算（wSOL）与租金一起关账退回 liq_vault。
    //    通道归 config（本条指令内建、本条指令内关），关账也用 config 签。
    close_account_signed(
        &ctx.accounts.token_b_program.to_account_info(),
        &ctx.accounts.wsol_ata.to_account_info(),
        &ctx.accounts.liq_vault.to_account_info(),
        &ctx.accounts.config.to_account_info(),
        &[cfg_seeds],
    )?;
    // 押金退回调用者（关账已把那笔租金送回金库，一进一出净账为 0）。
    // 金库归 system 程序，只能走 system transfer，不能直接改 lamports。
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

// ---------------------------------------------------------------- 池费领取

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

    /// CHECK: WSOL mint 常量
    #[account(address = WSOL_MINT)]
    pub wsol_mint: UncheckedAccount<'info>,

    /// CHECK: 这枚币自己的 WSOL ATA（owner = 本币的 token_config），地址由 (token_config, WSOL) 唯一确定。
    /// 旧口径是全平台共用 config 名下那一个：任何币领费时 close 都会把别的币加池剩下的 WSOL
    /// 一并卷进自己的 TokenConfig、再按 85% 分给 creator。现在每币一账户，借不到别人的钱。
    #[account(mut)]
    pub wsol_ata: UncheckedAccount<'info>,

    /// 收款 ATA（币侧）。归「position NFT 的持有者」：母币是 config、子币是这枚币自己的 token_config。
    /// 和 bind_pool 的加固二、fees.rs 的 creator 口径完全一致 —— 三处必须是同一个 owner，
    /// 否则 DAMM 的 ClaimPositionFee 会按 NFT 归属报 InvalidAuthority（6053，本地实测）。
    /// 这条指令跨母子通用（任何币都可能迁到 DAMM），所以必须分流，不能写死 config。
    #[account(
        mut,
        constraint = pair_ata.mint == fair_mint.key() @ FairError::InvalidParameter,
        constraint = pair_ata.owner ==
            if token_config.is_mother { config.key() } else { token_config.key() }
            @ FairError::InvalidParameter
    )]
    pub pair_ata: InterfaceAccount<'info, TokenAccount>,

    #[account(seeds = [ALLOWED_DAMM_SEED, damm_program.key().as_ref()], bump = allowed_damm.bump)]
    pub allowed_damm: Account<'info, AllowedDamm>,

    /// CHECK: 外部 AMM 程序
    pub damm_program: UncheckedAccount<'info>,
    /// CHECK: 池
    pub pool: UncheckedAccount<'info>,
    /// CHECK: 池权限
    pub pool_authority: UncheckedAccount<'info>,
    /// CHECK: 池金库 a
    #[account(mut)]
    pub token_a_vault: UncheckedAccount<'info>,
    /// CHECK: 池金库 b
    #[account(mut)]
    pub token_b_vault: UncheckedAccount<'info>,
    /// CHECK: position
    #[account(mut, address = token_config.position @ FairError::PoolNotBound)]
    pub position: UncheckedAccount<'info>,
    /// CHECK: position NFT 账户
    pub position_nft_account: UncheckedAccount<'info>,
    /// CHECK: 事件权限
    pub event_authority: UncheckedAccount<'info>,

    pub token_a_program: Interface<'info, TokenInterface>,
    pub token_b_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
    /// CHECK: 本次调用者。WSOL 通道押金必须由「system 程序名下的签名者」垫付（PDA 当 payer
    /// 会被 ATA 程序的 system create_account 拒掉），本笔结束前原额退回，净账为 0。
    #[account(mut)]
    pub payer: Signer<'info>,
}

pub fn claim_pool_fee(ctx: Context<ClaimPoolFee>) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    // 池必须是这个币自己绑定的那个池。外部 AMM 虽然也会按 position 校验，但绑定关系
    // 应该由本程序先认：拿另一个池来领费，不该走到 CPI 那一步才被拒。
    require_keys_eq!(
        ctx.accounts.pool.key(),
        ctx.accounts.token_config.pool,
        FairError::PoolNotBound
    );

    let a = &ctx.accounts.allowed_damm;
    require!(a.active, FairError::DammNotAllowed);
    require_keys_eq!(
        ctx.accounts.damm_program.key(),
        a.program,
        FairError::DammNotAllowed
    );

    // WSOL 通道：必须是这枚币自己的 ATA（(token_config, WSOL) 唯一确定），
    // 不再借用 config 名下全平台共用的那一个。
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
    // 通道不存在就先建出来：押金由本次调用者垫，关账时随费一起落到 token_config、
    // 本笔结束前再把那一份原额退给调用者，token_config 的净增额恰好就是本次池费。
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

    // 这次 CPI 的 owner 必须是「position NFT 的持有者」，DAMM 只认它签名：
    //   母币 —— 建池第 5 步把 creator 转给了 config，NFT 落在 config 名下；
    //   子币 —— creator 是这枚币自己的 token_config（曲线费也只认它签），NFT 落在 token_config 名下。
    // 和 bind_pool 加固二、fees.rs claim_curve_fees 是同一个 owner 口径，三处必须一致。
    let is_mother = ctx.accounts.token_config.is_mother;
    let owner_info = if is_mother {
        ctx.accounts.config.to_account_info()
    } else {
        ctx.accounts.token_config.to_account_info()
    };
    let owner_key = owner_info.key();
    let signer_groups: [&[&[u8]]; 1] = if is_mother { [cfg_seeds] } else { [tc_seeds] };

    let mut data = Vec::with_capacity(8);
    data.extend_from_slice(&CLAIM_POSITION_FEE_DISC);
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

    // wSOL 解包：关掉这枚币自己的 ATA，把「刚领到的费 + 自己垫的租金」一起退回到 token_config。
    // 租金本来就是 token_config 出的，所以它的净增额恰好就是本次池费；
    // 后续 split_*_fees 按 4/3/2/1 或 85/10/5 分账，钱不落在任何人的私钥里。
    close_account_signed(
        &ctx.accounts.token_b_program.to_account_info(),
        &ctx.accounts.wsol_ata.to_account_info(),
        &ctx.accounts.token_config.to_account_info(),
        &ctx.accounts.token_config.to_account_info(),
        &[tc_seeds],
    )?;
    // 押金退回调用者：token_config 本次净增 = 池费 + 押金，减掉押金才是真费。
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
