use anchor_lang::prelude::*;
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_interface::{Mint, TokenAccount, TokenInterface};

use crate::constants::*;
use crate::errors::FairError;
use crate::instructions::curve::verify_curve_pool;
use crate::state::{AllowedCurve, AllowedExit, Config, ExitMode, LaunchReceipt, TokenConfig};
use crate::utils::{pubkey_at, u64_at};

#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct TokenMeta {
    pub name: [u8; 32],
    pub symbol: [u8; 10],
    pub uri: [u8; 200],
}

/// 出口账户的 owner 若落在代币程序上，就是一枚可以被 authority 关闭并取走租金的
/// 普通代币账户 —— 对外承诺的 85% 落点随时会消失，一律拒绝。
pub(crate) fn token_like_owner(owner: &Pubkey) -> bool {
    *owner == anchor_spl::token::ID || *owner == anchor_spl::token_2022::ID
}

/// 升级加载器（BPFLoaderUpgradeable / BPFLoader2 / BPFLoader）持有的是 ProgramData 一类
/// 可回收账户：程序升级权可以把余额转走，同样不能作为出口落点。
pub(crate) fn loader_owned(owner: &Pubkey) -> bool {
    use anchor_lang::solana_program::bpf_loader;
    use anchor_lang::solana_program::bpf_loader_deprecated;
    use anchor_lang::solana_program::bpf_loader_upgradeable;
    *owner == bpf_loader_upgradeable::ID
        || *owner == bpf_loader::ID
        || *owner == bpf_loader_deprecated::ID
}

/// 注册一枚「已经存在」的币：mint 由曲线程序在它自己的建池指令里铸造并一次性铸满，
/// 本程序不建 mint、不铸币、不弃权（那些动作在曲线程序里已经做完），只做三件事：
///   1. 证明这枚 mint 确实是我们白名单里某一张表下、某个已建好的池子的 base mint；
///   2. 证明这枚 mint 已经铸满、增发与冻结权限都已弃权；
///   3. 落 TokenConfig 与发射凭据。
/// 用哪张表、哪个池，由调用方在账户里指定，合约只按白名单核对——以后换池换表不用改字节码。
fn verify_curve_backed_mint<'info>(
    a: &AllowedCurve,
    dbc_program: &UncheckedAccount<'info>,
    dbc_config: &UncheckedAccount<'info>,
    dbc_pool: &UncheckedAccount<'info>,
    mint: &InterfaceAccount<'info, Mint>,
    is_mother: bool,
) -> Result<(u64, Pubkey)> {
    require!(a.active, FairError::CurveNotAllowed);
    require_keys_eq!(dbc_program.key(), a.dbc_program, FairError::DbcProgramMismatch);
    require_keys_eq!(dbc_config.key(), a.dbc_config, FairError::DbcConfigMismatch);
    require!(dbc_program.executable, FairError::DbcProgramMismatch);
    require!(dbc_pool.owner == &a.dbc_program, FairError::CurveOwnerMismatch);

    // mint 本体：必须已铸满、且增发/冻结权限都不在人手里。
    require_eq!(mint.decimals, TOKEN_DECIMALS, FairError::SupplyMismatch);
    require_eq!(mint.supply, TOKEN_TOTAL_SUPPLY, FairError::SupplyMismatch);
    require!(mint.mint_authority.is_none(), FairError::MintNotImmutable);
    require!(mint.freeze_authority.is_none(), FairError::MintNotImmutable);

    let cfg_data = dbc_config.try_borrow_data()?;
    let pool_data = dbc_pool.try_borrow_data()?;
    verify_curve_pool(
        a,
        &dbc_config.key(),
        &cfg_data,
        &dbc_pool.key(),
        &pool_data,
        &mint.key(),
        is_mother,
    )?;

    let quote_reserve = if a.pool_quote_reserve_off > 0 {
        u64_at(&pool_data, a.pool_quote_reserve_off as usize)?
    } else {
        0
    };
    let creator = if a.pool_creator_off > 0 {
        pubkey_at(&pool_data, a.pool_creator_off as usize)?
    } else {
        Pubkey::default()
    };
    Ok((quote_reserve, creator))
}

// ---------------------------------------------------------------- 母币

#[derive(Accounts)]
pub struct CreateMotherMint<'info> {
    #[account(mut)]
    pub admin: Signer<'info>,

    #[account(
        mut,
        seeds = [CONFIG_SEED],
        bump = config.bump,
        has_one = admin @ FairError::Unauthorized
    )]
    pub config: Account<'info, Config>,

    /// 曲线程序已经建好池、铸满全量的母币 mint。这里只认，不建、不铸。
    #[account(mint::token_program = token_program)]
    pub mother_mint: InterfaceAccount<'info, Mint>,

    #[account(
        seeds = [ALLOWED_CURVE_SEED, dbc_program.key().as_ref(), dbc_config.key().as_ref()],
        bump = allowed_curve.bump
    )]
    pub allowed_curve: Account<'info, AllowedCurve>,

    /// CHECK: 曲线程序，仅比对白名单
    pub dbc_program: UncheckedAccount<'info>,

    /// CHECK: 曲线配置表，仅比对白名单与读取
    pub dbc_config: UncheckedAccount<'info>,

    /// CHECK: 本次建好的曲线池
    pub dbc_pool: UncheckedAccount<'info>,

    /// CHECK: 5% 的落点，PDA 派生；曲线程序把 leftover 提到它的 ATA
    #[account(seeds = [DEV_VAULT_SEED], bump)]
    pub dev_vault: UncheckedAccount<'info>,

    /// 5000 万实际落脚的地方：dev_vault 名下的 ATA，本指令顺手建好。
    ///
    /// 必须是 init_if_needed：ATA 地址由 (mint, dev_vault) 公开推导，任何人花一次租金
    /// 就能提前把它建出来，若用非幂等 `init`，母币将永远发不出来（永久 DoS）。
    /// 幂等重建时仍由 associated_token 约束强校验 mint / authority / token_program 三者。
    #[account(
        init_if_needed,
        payer = admin,
        associated_token::mint = mother_mint,
        associated_token::authority = dev_vault,
        associated_token::token_program = token_program
    )]
    pub dev_vault_ata: InterfaceAccount<'info, TokenAccount>,

    #[account(
        init,
        payer = admin,
        space = 8 + TokenConfig::INIT_SPACE,
        seeds = [TOKEN_CONFIG_SEED, mother_mint.key().as_ref()],
        bump
    )]
    pub token_config: Account<'info, TokenConfig>,

    #[account(
        init,
        payer = admin,
        space = 8 + LaunchReceipt::INIT_SPACE,
        seeds = [LAUNCH_RECEIPT_SEED, mother_mint.key().as_ref()],
        bump
    )]
    pub launch_receipt: Account<'info, LaunchReceipt>,

    pub token_program: Interface<'info, TokenInterface>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

pub fn create_mother_mint(ctx: Context<CreateMotherMint>, meta: TokenMeta) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    require!(
        ctx.accounts.config.mother_mint == Pubkey::default(),
        FairError::MotherMintExists
    );
    require_keys_eq!(
        ctx.accounts.dev_vault.key(),
        ctx.accounts.config.dev_vault,
        FairError::VaultMismatch
    );

    let (quote_reserve, pool_creator) = verify_curve_backed_mint(
        &ctx.accounts.allowed_curve,
        &ctx.accounts.dbc_program,
        &ctx.accounts.dbc_config,
        &ctx.accounts.dbc_pool,
        &ctx.accounts.mother_mint,
        true,
    )?;

    // 池的 creator 必须是本程序的 config PDA：曲线程序那 80% 只认 creator 签名，
    // 建池的人（keeper）若把 creator 留给自己，钱就永远收不进协议。这里失败即拒绝注册。
    require!(
        ctx.accounts.allowed_curve.pool_creator_off >= 8,
        FairError::InvalidParameter
    );
    require_keys_eq!(
        pool_creator,
        ctx.accounts.config.key(),
        FairError::CurveShapeMismatch
    );

    // 白名单若登记了 leftover 偏移，就当场核对：5% 只能落进我们的 dev_vault，
    // 落进任何别人的地址都直接失败——这条错在发射前发现，而不是等 400 SOL 跑完才发现。
    if ctx.accounts.allowed_curve.cfg_leftover_off > 0 {
        let cfg_data = ctx.accounts.dbc_config.try_borrow_data()?;
        let leftover = pubkey_at(
            &cfg_data,
            ctx.accounts.allowed_curve.cfg_leftover_off as usize,
        )?;
        require_keys_eq!(
            leftover,
            ctx.accounts.dev_vault.key(),
            FairError::LeftoverReceiverMismatch
        );
    }

    let now = Clock::get()?.unix_timestamp;
    let mint_key = ctx.accounts.mother_mint.key();

    let tc = &mut ctx.accounts.token_config;
    tc.mint = mint_key;
    tc.creator = ctx.accounts.admin.key();
    tc.is_mother = true;
    tc.name = meta.name;
    tc.symbol = meta.symbol;
    tc.uri = meta.uri;
    tc.exit_mode = ExitMode::Creator;
    tc.exit_program = Pubkey::default();
    tc.exit_data_hash = [0u8; 32];
    tc.curve_pool = ctx.accounts.dbc_pool.key();
    tc.curve_config = ctx.accounts.dbc_config.key();
    tc.pool = Pubkey::default();
    tc.position = Pubkey::default();
    tc.position_nft = Pubkey::default();
    tc.init_at = now;
    tc.migrated = false;
    tc.bump = ctx.bumps.token_config;

    let receipt = &mut ctx.accounts.launch_receipt;
    receipt.mint = mint_key;
    receipt.mother_mint = mint_key;
    receipt.pool = ctx.accounts.dbc_pool.key();
    // 链上 creator 以池子里记的为准；表里没登记该偏移时退回签名人。
    // 凭据记的是「人」：池的 creator 已经固定成本程序 PDA，不再有溯源价值。
    receipt.creator = ctx.accounts.admin.key();
    receipt.is_mother = true;
    receipt.raised_lamports = quote_reserve;
    receipt.at_slot = Clock::get()?.slot;
    receipt.at_time = now;
    receipt.bump = ctx.bumps.launch_receipt;

    let config = &mut ctx.accounts.config;
    config.mother_mint = mint_key;
    config.token_count = config.token_count.saturating_add(1);
    // 释放计时不在这里起跑：要等迁移完成、leftover 真的提进 dev_vault 之后（bind_pool）。

    emit!(LaunchRecorded {
        mint: mint_key,
        pool: ctx.accounts.dbc_pool.key(),
        is_mother: true,
        raised_lamports: quote_reserve,
    });
    Ok(())
}

// ---------------------------------------------------------------- 子币

#[derive(Accounts)]
pub struct CreateChildToken<'info> {
    #[account(mut)]
    pub creator: Signer<'info>,

    #[account(mut, seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    /// 曲线程序已经建好池、铸满全量的子币 mint。这里只认，不建、不铸。
    /// `signer` 是抢注护栏：注册人必须持有这枚 mint 的密钥，见 handler 里的说明。
    #[account(signer, mint::token_program = token_program)]
    pub child_mint: InterfaceAccount<'info, Mint>,

    #[account(
        seeds = [ALLOWED_CURVE_SEED, dbc_program.key().as_ref(), dbc_config.key().as_ref()],
        bump = allowed_curve.bump
    )]
    pub allowed_curve: Account<'info, AllowedCurve>,

    /// CHECK: 曲线程序，仅比对白名单
    pub dbc_program: UncheckedAccount<'info>,

    /// CHECK: 曲线配置表，仅比对白名单与读取
    pub dbc_config: UncheckedAccount<'info>,

    /// CHECK: 本次建好的曲线池
    pub dbc_pool: UncheckedAccount<'info>,

    #[account(
        init,
        payer = creator,
        space = 8 + TokenConfig::INIT_SPACE,
        seeds = [TOKEN_CONFIG_SEED, child_mint.key().as_ref()],
        bump
    )]
    pub token_config: Account<'info, TokenConfig>,

    #[account(
        init,
        payer = creator,
        space = 8 + LaunchReceipt::INIT_SPACE,
        seeds = [LAUNCH_RECEIPT_SEED, child_mint.key().as_ref()],
        bump
    )]
    pub launch_receipt: Account<'info, LaunchReceipt>,

    /// CHECK: 运营金库（发币手续费 0.01 SOL 的落点），地址由 config 定死
    #[account(mut, address = config.ops_vault @ FairError::VaultMismatch)]
    pub ops_vault: UncheckedAccount<'info>,

    pub token_program: Interface<'info, TokenInterface>,
    pub system_program: Program<'info, System>,
}

pub fn create_child_token(
    ctx: Context<CreateChildToken>,
    meta: TokenMeta,
    exit_mode: ExitMode,
    exit_program: Pubkey,
    exit_data_hash: [u8; 32],
) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    // 抢注护栏：注册签名者必须就是建池人。
    // 池子建好后 creator 已经转给 token_config PDA，而那个 PDA 地址对所有人都是公开可算的：
    // 只比 `pool_creator == PDA` 的话，任何人看到池子建好都能抢先调这条指令、把自己写进
    // `tc.creator`，之后分账时领走这枚币 85%。mint 密钥只有建池人手里有（建池前本地生成、
    // 建池那一刻才公开地址），所以要求 `child_mint` 本人签名——没私钥就写不进 creator。
    // 账户表上已有 `signer` 约束，这里再断言一次，防止日后被人把那条约束删掉。
    require!(
        ctx.accounts.child_mint.to_account_info().is_signer,
        FairError::NotPoolCreator
    );
    // 子币只要求母币已铸出，不等母币曲线迁移完成：母币池还没起来时也能发子币，
    // 否则母币一旦卡在曲线上（比如募不满），整个平台连一枚子币都发不出去。
    require!(
        ctx.accounts.config.mother_mint != Pubkey::default(),
        FairError::MotherMintMissing
    );

    // 三个出口都开放（Creator 0 / MotherLiquidity 1 / External 2）。
    // External 的 85% 直接付给 creator 在 AllowedExit 里预登记的唯一地址（由 admin 治理登记），
    // 合约只做转账、不 CPI 调外部程序 —— 没有跨程序调用，就没有外部程序返错把分账整笔回滚的风险。
    // 2026-12-13 复核补正（第二版）：三条出路设计已定，External 出口必须是程序持有的 PDA。
    // 普通钱包（System-owned）不再允许：登记时即拒，避免 85% 落到单个私钥上。
    // 反对“任意同 owner 账户”放行。
    // 注意 set_exit_active(false) 只影响以后新建的币，不会停止已发行的 External 币继续向原地址分账。
    match exit_mode {
        ExitMode::External => {
            require!(exit_program != Pubkey::default(), FairError::InvalidExitMode);
            // 2026-12-13 复核 P0-01：此前 remaining_accounts[0] 同时被要求
            // `== exit_program` 和 `!= exit_program`，两条互斥，任何 External 创建都必失败。
            // 现在账户面固定为两枚：
            //   [0] AllowedExit PDA（由 destination 派生，admin 预登记）
            //   [1] destination 本身（85% 的唯一收款地址，写进 TokenConfig.exit_program）
            // 没有任何「同 owner 的任意账户」可以替代，登记哪一枚就只能付给哪一枚。
            let allowed_ai = ctx
                .remaining_accounts
                .first()
                .ok_or(FairError::InvalidExitMode)?;
            let dest_ai = ctx
                .remaining_accounts
                .get(1)
                .ok_or(FairError::InvalidExitMode)?;
            require_keys_eq!(*dest_ai.key, exit_program, FairError::InvalidParameter);

            let (expected_exit, exit_bump) = Pubkey::find_program_address(
                &[ALLOWED_EXIT_SEED, dest_ai.key.as_ref()],
                &crate::ID,
            );
            require_keys_eq!(*allowed_ai.key, expected_exit, FairError::InvalidParameter);
            require_keys_eq!(
                *allowed_ai.owner,
                crate::ID,
                FairError::InvalidParameter
            );
            let allowed = AllowedExit::try_deserialize(&mut &allowed_ai.data.borrow()[..])
                .map_err(|_| error!(FairError::InvalidParameter))?;
            require!(allowed.active, FairError::InvalidParameter);
            require!(
                allowed.bump == exit_bump,
                FairError::InvalidParameter
            );
            require_keys_eq!(allowed.destination, exit_program, FairError::InvalidParameter);
            require_keys_eq!(
                allowed.owner_program,
                *dest_ai.owner,
                FairError::InvalidParameter
            );

            // destination 本体的结构约束（与登记时同口径，防止登记后被改属性）：
            // 不能是可执行程序账户、本协议自有账户、代币账户、升级加载器账户。
            // 2026-12-13 第二批复核：三条出路设计已定，External 出口必须是程序持有的 PDA。
            // 这里再拒一次 System-owned —— 即使链上遗留着旧版（允许普通钱包）登记的 AllowedExit，
            // 升级后也不能拿它建币；不能只靠登记端拦截。
            require!(
                *dest_ai.owner != anchor_lang::system_program::ID,
                FairError::InvalidParameter
            );
            require!(!dest_ai.executable, FairError::InvalidParameter);
            require!(
                !token_like_owner(dest_ai.owner)
                    && *dest_ai.owner != crate::ID
                    && !loader_owned(dest_ai.owner),
                FairError::InvalidParameter
            );
            // 按该账户实际 data 长度判断租金豁免（旧写法 minimum_balance(0) 会低估有数据的 PDA）。
            require!(
                anchor_lang::solana_program::rent::Rent::get()?
                    .is_exempt(dest_ai.lamports(), dest_ai.data_len()),
                FairError::InvalidParameter
            );
        }
        _ => {
            require!(
                exit_program == Pubkey::default() && exit_data_hash == [0u8; 32],
                FairError::InvalidExitMode
            );
        }
    }

    let (quote_reserve, pool_creator) = verify_curve_backed_mint(
        &ctx.accounts.allowed_curve,
        &ctx.accounts.dbc_program,
        &ctx.accounts.dbc_config,
        &ctx.accounts.dbc_pool,
        &ctx.accounts.child_mint,
        false,
    )?;

    // 子币池的 creator 必须转给这枚币自己的 token_config PDA：曲线费只认 creator 签名，
    // 留在 keeper 或任何人手里，这笔钱就永远收不进协议。
    require!(
        ctx.accounts.allowed_curve.pool_creator_off >= 8,
        FairError::InvalidParameter
    );
    require_keys_eq!(
        pool_creator,
        ctx.accounts.token_config.key(),
        FairError::CurveShapeMismatch
    );

    let now = Clock::get()?.unix_timestamp;
    let mint_key = ctx.accounts.child_mint.key();

    let tc = &mut ctx.accounts.token_config;
    tc.mint = mint_key;
    // 85% 的去处认签名人：池子的 creator 是 token_config PDA（收手续费用），不当收款人。
    tc.creator = ctx.accounts.creator.key();
    tc.is_mother = false;
    tc.name = meta.name;
    tc.symbol = meta.symbol;
    tc.uri = meta.uri;
    tc.exit_mode = exit_mode;
    tc.exit_program = exit_program;
    tc.exit_data_hash = exit_data_hash;
    // 出口在这一刻定死：三种出口都没有 setter，发币后任何一方都改不了这 85% 的落点。
    // 这是对外承诺，也是白皮书「选定后不可变」的链上依据。`exit_mode` 本身就是全部答案。
    tc.curve_pool = ctx.accounts.dbc_pool.key();
    tc.curve_config = ctx.accounts.dbc_config.key();
    tc.pool = Pubkey::default();
    tc.position = Pubkey::default();
    tc.position_nft = Pubkey::default();
    tc.init_at = now;
    tc.migrated = false;
    tc.bump = ctx.bumps.token_config;

    let receipt = &mut ctx.accounts.launch_receipt;
    receipt.mint = mint_key;
    receipt.mother_mint = ctx.accounts.config.mother_mint;
    receipt.pool = ctx.accounts.dbc_pool.key();
    // 凭据记的是「人」：池的 creator 已经固定成 token_config PDA，不再有溯源价值。
    receipt.creator = ctx.accounts.creator.key();
    receipt.is_mother = false;
    receipt.raised_lamports = quote_reserve;
    receipt.at_slot = Clock::get()?.slot;
    receipt.at_time = now;
    receipt.bump = ctx.bumps.launch_receipt;

    let config = &mut ctx.accounts.config;
    config.token_count = config.token_count.saturating_add(1);

    // 发币固定手续费：0.01 SOL，payer → 运营金库。放在最后一步：
    // 前面任何一条断言打回，整笔交易原子回滚，不会出现「收了钱没发成币」。
    // 金额是常量、没有 setter；只有走本程序登记的发币才收得到（绕过平台直接建池的人
    // 本来就拿不到曲线费分成与迁移绑定）。
    //
    // 必须走 System 程序的 CPI，不能直接改 lamports：payer 是 System-owned 账户，
    // 本程序没有它的所有权，直改余额会被运行时判成
    // 「instruction spent from the balance of an account it does not own」
    // （2026-12-09 本地回归第一次就是这么失败的）。
    anchor_lang::system_program::transfer(
        CpiContext::new(
            ctx.accounts.system_program.to_account_info(),
            anchor_lang::system_program::Transfer {
                from: ctx.accounts.creator.to_account_info(),
                to: ctx.accounts.ops_vault.to_account_info(),
            },
        ),
        CREATE_FEE_LAMPORTS,
    )?;

    emit!(LaunchRecorded {
        mint: mint_key,
        pool: ctx.accounts.dbc_pool.key(),
        is_mother: false,
        raised_lamports: quote_reserve,
    });
    Ok(())
}

#[event]
pub struct LaunchRecorded {
    pub mint: Pubkey,
    pub pool: Pubkey,
    pub is_mother: bool,
    pub raised_lamports: u64,
}

