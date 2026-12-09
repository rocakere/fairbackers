use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::invoke_signed;
use anchor_spl::associated_token::{
    create_idempotent, get_associated_token_address_with_program_id, AssociatedToken, Create,
};
use anchor_spl::token_interface::{Mint, TokenInterface};

use crate::constants::*;
use crate::errors::FairError;
use crate::state::{AllowedCurve, Config, ExitMode, TokenConfig};
use crate::utils::{close_account_signed, move_lamports, split_bps};

/// 曲线阶段与迁移后的手续费都落到该币的 TokenConfig 账户本身，
/// 于是「哪个币的钱」天然不混淆，任何人可无许可触发分账。

fn claimable(ai: &AccountInfo) -> Result<u64> {
    let rent = Rent::get()?.minimum_balance(ai.data_len());
    Ok(ai.lamports().saturating_sub(rent))
}

#[derive(Accounts)]
pub struct SplitMotherFees<'info> {
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [TOKEN_CONFIG_SEED, token_config.mint.as_ref()],
        bump = token_config.bump,
        constraint = token_config.is_mother @ FairError::InvalidParameter
    )]
    pub token_config: Account<'info, TokenConfig>,

    /// CHECK: 销毁金库
    #[account(mut, address = config.burn_vault @ FairError::VaultMismatch)]
    pub burn_vault: UncheckedAccount<'info>,

    /// CHECK: 分红金库
    #[account(mut, address = config.dividend_vault @ FairError::VaultMismatch)]
    pub dividend_vault: UncheckedAccount<'info>,

    /// CHECK: 加池金库
    #[account(mut, address = config.liq_vault @ FairError::VaultMismatch)]
    pub liq_vault: UncheckedAccount<'info>,

    /// CHECK: 运营金库
    #[account(mut, address = config.ops_vault @ FairError::VaultMismatch)]
    pub ops_vault: UncheckedAccount<'info>,
}

pub fn split_mother_fees(ctx: Context<SplitMotherFees>) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);

    let src = ctx.accounts.token_config.to_account_info();
    let total = claimable(&src)?;
    require!(total > 0, FairError::NothingToSplit);

    let parts = split_bps(
        total,
        &[
            MOTHER_BURN_BPS,
            MOTHER_DIVIDEND_BPS,
            MOTHER_LIQ_BPS,
            MOTHER_OPS_BPS,
        ],
    );

    move_lamports(&src, &ctx.accounts.burn_vault.to_account_info(), parts[0])?;
    move_lamports(
        &src,
        &ctx.accounts.dividend_vault.to_account_info(),
        parts[1],
    )?;
    move_lamports(&src, &ctx.accounts.liq_vault.to_account_info(), parts[2])?;
    move_lamports(&src, &ctx.accounts.ops_vault.to_account_info(), parts[3])?;

    emit!(MotherFeesSplit {
        mint: ctx.accounts.token_config.mint,
        total,
        burn: parts[0],
        dividend: parts[1],
        liquidity: parts[2],
        ops: parts[3],
    });
    Ok(())
}

#[derive(Accounts)]
pub struct SplitChildFees<'info> {
    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [TOKEN_CONFIG_SEED, token_config.mint.as_ref()],
        bump = token_config.bump,
        constraint = !token_config.is_mother @ FairError::InvalidParameter
    )]
    pub token_config: Account<'info, TokenConfig>,

    /// CHECK: 销毁金库（子币 10%）
    #[account(mut, address = config.burn_vault @ FairError::VaultMismatch)]
    pub burn_vault: UncheckedAccount<'info>,

    /// CHECK: 加池金库（子币 5%）
    #[account(mut, address = config.liq_vault @ FairError::VaultMismatch)]
    pub liq_vault: UncheckedAccount<'info>,

    /// CHECK: 85% 的去处。Creator 模式即创作者本人；MotherLiquidity 模式即加池金库；
    /// External 模式为外接程序的 fair_exit 轨道 PDA。三种情况都由指令内强比对。
    #[account(mut)]
    pub creator_dest: UncheckedAccount<'info>,

    /// CHECK: 仅 External 模式需要，作为被通知的外接程序
    pub exit_program: Option<UncheckedAccount<'info>>,
}

pub fn split_child_fees(ctx: Context<SplitChildFees>) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);

    let tc = &ctx.accounts.token_config;
    let mint = tc.mint;

    // 85% 出口强比对：地址必须是该模式下唯一合法的去处。
    let expected: Pubkey = match tc.exit_mode {
        ExitMode::Creator => tc.creator,
        ExitMode::MotherLiquidity => ctx.accounts.config.liq_vault,
        // 外部出口：creator 在创建时指定的那个程序账户，由它自己的业务逻辑决定钱怎么用。
        // 这里只比对地址，不再派生 PDA、也不 CPI 通知 —— 版本0 就是这个口径。
        ExitMode::External => tc.exit_program,
    };
    require_keys_eq!(
        ctx.accounts.creator_dest.key(),
        expected,
        FairError::InvalidExitMode
    );

    let src = ctx.accounts.token_config.to_account_info();
    let total = claimable(&src)?;
    require!(total > 0, FairError::NothingToSplit);

    let parts = split_bps(total, &[CHILD_CREATOR_BPS, CHILD_BURN_BPS, CHILD_LIQ_BPS]);

    move_lamports(&src, &ctx.accounts.creator_dest.to_account_info(), parts[0])?;
    move_lamports(&src, &ctx.accounts.burn_vault.to_account_info(), parts[1])?;
    move_lamports(&src, &ctx.accounts.liq_vault.to_account_info(), parts[2])?;

    emit!(ChildFeesSplit {
        mint,
        total,
        creator: parts[0],
        burn: parts[1],
        liquidity: parts[2],
    });
    Ok(())
}

#[event]
pub struct MotherFeesSplit {
    pub mint: Pubkey,
    pub total: u64,
    pub burn: u64,
    pub dividend: u64,
    pub liquidity: u64,
    pub ops: u64,
}

#[event]
pub struct ChildFeesSplit {
    pub mint: Pubkey,
    pub total: u64,
    pub creator: u64,
    pub burn: u64,
    pub liquidity: u64,
}

// ---------------------------------------------------------------- 曲线手续费领取

/// 把曲线阶段赚到的 80% 手续费从曲线池里领出来，落到该币自己的 `TokenConfig` 账户。
///
/// 为什么必须由本程序做：曲线程序只认「池的 creator」签名，而我们把 creator 换成了
/// `TokenConfig` PDA——只有本程序签得出这把签名，keeper 拿不到。少这条指令，曲线期的钱
/// 就永远躺在池子里，谁也取不走。
///
/// 为什么每次都要白建 ATA：曲线程序要求 creator 名下的 base / WSOL 两个 ATA 存在，而领完
/// 我们会把 WSOL ATA 关掉（解包成 lamports），下一次不重建就会 `AccountNotInitialized`。
/// 版本0 在同一处踩过一次，这里照抄那道防线。
#[derive(Accounts)]
pub struct ClaimCurveFees<'info> {
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [TOKEN_CONFIG_SEED, token_config.mint.as_ref()],
        bump = token_config.bump
    )]
    pub token_config: Account<'info, TokenConfig>,

    #[account(address = token_config.mint @ FairError::InvalidParameter)]
    pub mint: InterfaceAccount<'info, Mint>,

    #[account(
        seeds = [ALLOWED_CURVE_SEED, dbc_program.key().as_ref(), dbc_config.key().as_ref()],
        bump = allowed_curve.bump
    )]
    pub allowed_curve: Account<'info, AllowedCurve>,

    /// CHECK: 曲线程序，仅比对白名单
    pub dbc_program: UncheckedAccount<'info>,

    /// CHECK: 曲线配置表，仅比对白名单
    pub dbc_config: UncheckedAccount<'info>,

    /// CHECK: 必须是注册时记下的那个池
    #[account(mut)]
    pub dbc_pool: UncheckedAccount<'info>,

    /// CHECK: 曲线程序的池权限 PDA，指令内现场推导核对
    pub dbc_pool_authority: UncheckedAccount<'info>,

    /// CHECK: 曲线程序的事件权限 PDA，指令内现场推导核对
    pub dbc_event_authority: UncheckedAccount<'info>,

    /// CHECK: 池的 base 金库（曲线程序 PDA，指令内现场推导核对）
    #[account(mut)]
    pub base_vault: UncheckedAccount<'info>,

    /// CHECK: 池的 quote 金库（同上）
    #[account(mut)]
    pub quote_vault: UncheckedAccount<'info>,

    /// CHECK: creator 名下的 base ATA，缺失则本指令顺手建
    #[account(mut)]
    pub creator_base_ata: UncheckedAccount<'info>,

    /// CHECK: creator 名下的 WSOL ATA，缺失则建、领完即关
    #[account(mut)]
    pub creator_wsol_ata: UncheckedAccount<'info>,

    #[account(address = WSOL_MINT)]
    pub wsol_mint: InterfaceAccount<'info, Mint>,

    pub token_program: Interface<'info, TokenInterface>,
    pub quote_token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

pub fn claim_curve_fees(ctx: Context<ClaimCurveFees>) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);

    let a = &ctx.accounts.allowed_curve;
    require!(a.active, FairError::CurveNotAllowed);
    require_keys_eq!(
        ctx.accounts.dbc_program.key(),
        a.dbc_program,
        FairError::DbcProgramMismatch
    );
    require_keys_eq!(
        ctx.accounts.dbc_config.key(),
        a.dbc_config,
        FairError::DbcConfigMismatch
    );
    require!(ctx.accounts.dbc_program.executable, FairError::DbcProgramMismatch);

    let mint_key = ctx.accounts.mint.key();
    let pool_key = ctx.accounts.dbc_pool.key();
    require_keys_eq!(
        ctx.accounts.token_config.curve_pool,
        pool_key,
        FairError::LaunchNotRecorded
    );
    require_keys_eq!(
        ctx.accounts.token_config.curve_config,
        a.dbc_config,
        FairError::DbcConfigMismatch
    );
    require!(
        ctx.accounts.dbc_pool.owner == &a.dbc_program,
        FairError::CurveOwnerMismatch
    );

    // 曲线程序的内部 PDA 一律现场推导：白名单换程序地址，这里跟着换，不留字面量。
    let (pool_authority, _) =
        Pubkey::find_program_address(&[DBC_POOL_AUTHORITY_SEED], &a.dbc_program);
    let (event_authority, _) =
        Pubkey::find_program_address(&[DBC_EVENT_AUTHORITY_SEED], &a.dbc_program);
    let (base_vault, _) = Pubkey::find_program_address(
        &[DBC_TOKEN_VAULT_SEED, mint_key.as_ref(), pool_key.as_ref()],
        &a.dbc_program,
    );
    let (quote_vault, _) = Pubkey::find_program_address(
        &[DBC_TOKEN_VAULT_SEED, WSOL_MINT.as_ref(), pool_key.as_ref()],
        &a.dbc_program,
    );

    require_keys_eq!(
        ctx.accounts.dbc_pool_authority.key(),
        pool_authority,
        FairError::CurveShapeMismatch
    );
    require_keys_eq!(
        ctx.accounts.dbc_event_authority.key(),
        event_authority,
        FairError::CurveShapeMismatch
    );
    require_keys_eq!(
        ctx.accounts.base_vault.key(),
        base_vault,
        FairError::CurveShapeMismatch
    );
    require_keys_eq!(
        ctx.accounts.quote_vault.key(),
        quote_vault,
        FairError::CurveShapeMismatch
    );

    // 池 creator 是谁，creator 侧 ATA 与签名就归谁：
    //   母币 —— creator = config PDA（建池第 5 步转过去）；
    //   子币 —— creator = 这枚币自己的 token_config PDA（曲线费只认 creator 签名，
    //           放到 config 就把所有子币的钱混成一个池，转不出 85% 单币口径）。
    let tc_info = ctx.accounts.token_config.to_account_info();
    let config_info = ctx.accounts.config.to_account_info();
    let is_mother = ctx.accounts.token_config.is_mother;
    let creator_info = if is_mother {
        config_info.clone()
    } else {
        tc_info.clone()
    };
    let creator_key = creator_info.key();

    let base_ata = get_associated_token_address_with_program_id(
        &creator_key,
        &mint_key,
        ctx.accounts.token_program.key,
    );
    let wsol_ata = get_associated_token_address_with_program_id(
        &creator_key,
        &WSOL_MINT,
        ctx.accounts.quote_token_program.key,
    );
    require_keys_eq!(
        ctx.accounts.creator_base_ata.key(),
        base_ata,
        FairError::VaultMismatch
    );
    require_keys_eq!(
        ctx.accounts.creator_wsol_ata.key(),
        wsol_ata,
        FairError::VaultMismatch
    );

    let bump_arr = [ctx.accounts.config.bump];
    let seed_slice: &[&[u8]] = &[CONFIG_SEED, &bump_arr];
    let tc_bump_arr = [ctx.accounts.token_config.bump];
    let tc_seeds: &[&[u8]] = &[TOKEN_CONFIG_SEED, mint_key.as_ref(), &tc_bump_arr];
    let signers_vec: Vec<&[&[u8]]> = if is_mother {
        vec![seed_slice]
    } else {
        vec![tc_seeds]
    };
    let signer: &[&[&[u8]]] = signers_vec.as_slice();

    // ATA 的押金一律"谁建谁付、谁付谁收"：只有本次真的新建了，才把那一笔租金原额退给
    // 本次 payer；早已存在的 ATA（别人垫过的）不产生任何退款，避免把别人的押金退给调用方。
    // 之前按固定 165 字节算押金是错的：Token-2022 的 ATA 可能带扩展、长度不同。
    let mut rent_paid: u64 = 0;

    rent_paid = rent_paid.saturating_add(ensure_ata(
        &ctx.accounts.associated_token_program.to_account_info(),
        &ctx.accounts.creator_base_ata.to_account_info(),
        &creator_info,
        &ctx.accounts.mint.to_account_info(),
        &ctx.accounts.payer.to_account_info(),
        &ctx.accounts.system_program.to_account_info(),
        &ctx.accounts.token_program.to_account_info(),
        signer,
    )?);
    rent_paid = rent_paid.saturating_add(ensure_ata(
        &ctx.accounts.associated_token_program.to_account_info(),
        &ctx.accounts.creator_wsol_ata.to_account_info(),
        &creator_info,
        &ctx.accounts.wsol_mint.to_account_info(),
        &ctx.accounts.payer.to_account_info(),
        &ctx.accounts.system_program.to_account_info(),
        &ctx.accounts.quote_token_program.to_account_info(),
        signer,
    )?);

    // 押金已在上面花掉，快照取在这里：gross 之后只反映「费 + close 收回的押金」。
    let before = tc_info.lamports();

    let mut data = Vec::with_capacity(24);
    data.extend_from_slice(&DBC_CLAIM_CREATOR_TRADING_FEE_DISC);
    data.extend_from_slice(&0u64.to_le_bytes()); // token 侧不领：费率只收 quote
    data.extend_from_slice(&u64::MAX.to_le_bytes()); // quote 侧全领

    let ix = Instruction {
        program_id: a.dbc_program,
        accounts: vec![
            AccountMeta::new_readonly(pool_authority, false),
            AccountMeta::new(pool_key, false),
            AccountMeta::new(base_ata, false),
            AccountMeta::new(wsol_ata, false),
            AccountMeta::new(base_vault, false),
            AccountMeta::new(quote_vault, false),
            AccountMeta::new_readonly(mint_key, false),
            AccountMeta::new_readonly(WSOL_MINT, false),
            AccountMeta::new_readonly(creator_key, true), // creator 本体（母币 config PDA / 子币 token_config PDA）
            AccountMeta::new_readonly(*ctx.accounts.token_program.key, false),
            AccountMeta::new_readonly(*ctx.accounts.quote_token_program.key, false),
            AccountMeta::new_readonly(event_authority, false),
            AccountMeta::new_readonly(a.dbc_program, false),
        ],
        data,
    };
    invoke_signed(
        &ix,
        &[
            ctx.accounts.dbc_program.to_account_info(),
            ctx.accounts.dbc_pool.to_account_info(),
            ctx.accounts.creator_base_ata.to_account_info(),
            ctx.accounts.creator_wsol_ata.to_account_info(),
            ctx.accounts.base_vault.to_account_info(),
            ctx.accounts.quote_vault.to_account_info(),
            ctx.accounts.mint.to_account_info(),
            ctx.accounts.wsol_mint.to_account_info(),
            creator_info.clone(),
            ctx.accounts.token_program.to_account_info(),
            ctx.accounts.quote_token_program.to_account_info(),
            ctx.accounts.dbc_event_authority.to_account_info(),
            ctx.accounts.dbc_pool_authority.to_account_info(),
        ],
        signer,
    )?;

    // 解包：WSOL ATA 的 owner 是池 creator（母币 config / 子币 token_config），
    // 关账签名也归它；钱仍落进 token_config，这样「哪个币的钱」不变，
    // 分账指令照旧只读 token_config 余额。
    close_account_signed(
        &ctx.accounts.quote_token_program.to_account_info(),
        &ctx.accounts.creator_wsol_ata.to_account_info(),
        &tc_info,
        &creator_info,
        signer,
    )?;

    // gross 里含本次新建 ATA 的押金往返；只把「本次真花掉的租金」退给调用方，
    // token_config 只剩真费。没有新建就没有退款。
    let gross = tc_info.lamports().saturating_sub(before);
    let refund = rent_paid.min(gross);
    if refund > 0 {
        move_lamports(&tc_info, &ctx.accounts.payer.to_account_info(), refund)?;
    }
    let net = gross.saturating_sub(refund);

    emit!(CurveFeesClaimed {
        mint: mint_key,
        gross,
        net,
    });
    Ok(())
}

/// ATA 不存在就补建，返回本次实际付掉的租金（已存在则返回 0）。
/// 上一个领取动作会把 WSOL ATA 关掉，所以这不是一次性动作。
pub(crate) fn ensure_ata<'info>(
    ata_program: &AccountInfo<'info>,
    ata: &AccountInfo<'info>,
    authority: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    payer: &AccountInfo<'info>,
    system_program: &AccountInfo<'info>,
    token_program: &AccountInfo<'info>,
    signer: &[&[&[u8]]],
) -> Result<u64> {
    if ata.owner != &anchor_lang::system_program::ID {
        return Ok(0);
    }
    create_idempotent(CpiContext::new_with_signer(
        ata_program.clone(),
        Create {
            payer: payer.clone(),
            associated_token: ata.clone(),
            authority: authority.clone(),
            mint: mint.clone(),
            system_program: system_program.clone(),
            token_program: token_program.clone(),
        },
        signer,
    ))?;
    // 建完之后账户余额就是这笔 ATA 的真实租金，不用按写死的长度去猜。
    Ok(ata.lamports())
}

#[event]
pub struct CurveFeesClaimed {
    pub mint: Pubkey,
    pub gross: u64,
    pub net: u64,
}
