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

/// If an exit account's owner is a token program it is an ordinary token account that its authority can close and take the rent for, so the promised 85% destination can vanish at any time and is always rejected.

pub(crate) fn token_like_owner(owner: &Pubkey) -> bool {
    *owner == anchor_spl::token::ID || *owner == anchor_spl::token_2022::ID
}

/// Upgrade loaders (BPFLoaderUpgradeable, BPFLoader2, BPFLoader) hold reclaimable accounts such as ProgramData, whose balance the upgrade authority can move out, so they cannot serve as an exit destination either.

pub(crate) fn loader_owned(owner: &Pubkey) -> bool {
    use anchor_lang::solana_program::bpf_loader;
    use anchor_lang::solana_program::bpf_loader_deprecated;
    use anchor_lang::solana_program::bpf_loader_upgradeable;
    *owner == bpf_loader_upgradeable::ID
        || *owner == bpf_loader::ID
        || *owner == bpf_loader_deprecated::ID
}

/// Register a token that already exists. The mint is created and fully minted by the curve program inside its own pool-creation instruction, so this program does not create the mint, mint tokens or renounce authorities; the curve program already did all of that. Three things happen here: prove the mint is the base mint of an existing pool under one of our whitelisted tables, prove it is fully minted with mint and freeze authorities renounced, and write TokenConfig plus the launch receipt. Which table and pool to use is specified by the caller in the accounts and checked against the whitelist, so switching pools or tables never needs a bytecode change.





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

    // The mint itself must be fully minted, with mint and freeze authorities no longer held by anyone.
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

// ---------------------------------------------------------------- mother token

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

    /// The mother mint whose pool the curve program already built and fully minted. Recognized here only; nothing is created or minted.
    #[account(mint::token_program = token_program)]
    pub mother_mint: InterfaceAccount<'info, Mint>,

    #[account(
        seeds = [ALLOWED_CURVE_SEED, dbc_program.key().as_ref(), dbc_config.key().as_ref()],
        bump = allowed_curve.bump
    )]
    pub allowed_curve: Account<'info, AllowedCurve>,

    /// CHECK: curve program, compared against the whitelist only
    pub dbc_program: UncheckedAccount<'info>,

    /// CHECK: curve config table, compared against the whitelist and read only
    pub dbc_config: UncheckedAccount<'info>,

    /// CHECK: the curve pool built in this launch
    pub dbc_pool: UncheckedAccount<'info>,

    /// CHECK: destination of the 5%, a derived PDA whose ATA receives the leftover from the curve program
    #[account(seeds = [DEV_VAULT_SEED], bump)]
    pub dev_vault: UncheckedAccount<'info>,

    /// Where the 50,000,000 actually land: the ATA owned by dev_vault, created here in passing.
    ///
    /// This must be init_if_needed: the ATA address is publicly derivable from (mint, dev_vault), so anyone can pay one rent and create it in advance, and a non-idempotent init would then make the mother token impossible to launch, a permanent DoS. Idempotent re-creation still enforces mint, authority and token_program through the associated_token constraint.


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

    // The pool creator must be this program's config PDA: the curve program's 80% only accepts the creator's signature, so a keeper that left the creator as itself would make the money unreachable for the protocol forever. Failing here rejects the registration.

    require!(
        ctx.accounts.allowed_curve.pool_creator_off >= 8,
        FairError::InvalidParameter
    );
    require_keys_eq!(
        pool_creator,
        ctx.accounts.config.key(),
        FairError::CurveShapeMismatch
    );

    // If the whitelist registered a leftover offset, check it on the spot: the 5% may only land in our dev_vault, and any other address fails immediately, so the error appears before launch instead of after 400 SOL of trading.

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
    // The on-chain creator follows what the pool records, falling back to the signer when the table has no such offset. The receipt records a person: the pool creator is already pinned to this program's PDA and no longer useful for attribution.

    receipt.creator = ctx.accounts.admin.key();
    receipt.is_mother = true;
    receipt.raised_lamports = quote_reserve;
    receipt.at_slot = Clock::get()?.slot;
    receipt.at_time = now;
    receipt.bump = ctx.bumps.launch_receipt;

    let config = &mut ctx.accounts.config;
    config.mother_mint = mint_key;
    config.token_count = config.token_count.saturating_add(1);
    // The vesting clock does not start here; it waits until migration completes and the leftover is actually withdrawn into dev_vault (bind_pool).

    emit!(LaunchRecorded {
        mint: mint_key,
        pool: ctx.accounts.dbc_pool.key(),
        is_mother: true,
        raised_lamports: quote_reserve,
    });
    Ok(())
}

// ---------------------------------------------------------------- child token

#[derive(Accounts)]
pub struct CreateChildToken<'info> {
    #[account(mut)]
    pub creator: Signer<'info>,

    #[account(mut, seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    /// The child mint whose pool the curve program already built and fully minted. Recognized here only. The signer is the anti-front-running guard: the registrant must hold this mint's key, see the note in the handler.

    #[account(signer, mint::token_program = token_program)]
    pub child_mint: InterfaceAccount<'info, Mint>,

    #[account(
        seeds = [ALLOWED_CURVE_SEED, dbc_program.key().as_ref(), dbc_config.key().as_ref()],
        bump = allowed_curve.bump
    )]
    pub allowed_curve: Account<'info, AllowedCurve>,

    /// CHECK: curve program, compared against the whitelist only
    pub dbc_program: UncheckedAccount<'info>,

    /// CHECK: curve config table, compared against the whitelist and read only
    pub dbc_config: UncheckedAccount<'info>,

    /// CHECK: the curve pool built in this launch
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

    /// CHECK: operations vault, destination of the 0.01 SOL launch fee, with the address fixed by config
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
    // Anti-front-running guard: the registering signer must be the pool creator. After the pool is built the creator has been transferred to the token_config PDA, whose address is publicly derivable, so comparing pool_creator against that PDA alone would let anyone who sees the pool call this instruction first, write themselves into tc.creator, and later collect this token's 85%. Only the creator holds the mint key, generated locally before pool creation and revealed at creation, so child_mint itself must sign; without the private key nobody can write the creator. The signer constraint is already in the account struct and is asserted again here in case it is removed later.





    require!(
        ctx.accounts.child_mint.to_account_info().is_signer,
        FairError::NotPoolCreator
    );
    // Children only require the mother to be minted, not its curve to have finished migrating: children can launch before the mother's pool is up, otherwise a mother stuck on the curve would block every child launch on the platform.

    require!(
        ctx.accounts.config.mother_mint != Pubkey::default(),
        FairError::MotherMintMissing
    );

    // All three exits are enabled (Creator 0, MotherLiquidity 1, External 2). In External mode the 85% is paid directly to the single address pre-registered in AllowedExit by the admin, and the contract only transfers without calling the external program, so no cross-program call can fail and roll back the whole split. 2026-12-13 review correction, second version: the three-exit design is final and an External exit must be a program-held PDA. Plain System-owned wallets are no longer accepted and are rejected at registration, so the 85% never lands on a single private key. Allowing any account with the same owner is explicitly rejected. Note that set_exit_active(false) only affects tokens created afterwards and does not stop an already launched External token from paying its original address.






    match exit_mode {
        ExitMode::External => {
            require!(exit_program != Pubkey::default(), FairError::InvalidExitMode);
            // 2026-12-13 review P0-01: previously remaining_accounts[0] was required both to equal and to differ from exit_program, two mutually exclusive rules that made every External creation fail. The account surface is now fixed at two accounts: [0] the AllowedExit PDA derived from destination and pre-registered by admin, and [1] the destination itself, the single 85% recipient written into TokenConfig.exit_program. No other account with the same owner can substitute, so whichever account was registered is the only one that can be paid.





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

            // Structural constraints on the destination, the same convention as at registration so attributes cannot change afterwards: it may not be an executable program account, one of our own accounts, a token account or an upgrade-loader account. Second review pass on 2026-12-13: the three-exit design is final and an External exit must be a program-held PDA. A System-owned account is rejected again here, because an AllowedExit registered by an older version that allowed plain wallets must not be usable after the upgrade; the registration side alone is not enough.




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
            // Rent exemption is judged from the account's actual data length; the old minimum_balance(0) underestimated PDAs that hold data.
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

    // The child pool creator must be transferred to this token's own token_config PDA: curve fees only accept the creator's signature, and if it stays with the keeper or anyone else the money never reaches the protocol.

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
    // The 85% destination is attributed to the signer: the pool creator is the token_config PDA, which collects fees and is not the recipient.
    tc.creator = ctx.accounts.creator.key();
    tc.is_mother = false;
    tc.name = meta.name;
    tc.symbol = meta.symbol;
    tc.uri = meta.uri;
    tc.exit_mode = exit_mode;
    tc.exit_program = exit_program;
    tc.exit_data_hash = exit_data_hash;
    // The exit is fixed at this moment: none of the three exits has a setter, so no party can change where the 85% goes after launch. This is the public commitment and the on-chain basis for the whitepaper claim that the choice is immutable; exit_mode is the whole answer.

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
    // The receipt records a person: the pool creator is already pinned to the token_config PDA and no longer useful for attribution.
    receipt.creator = ctx.accounts.creator.key();
    receipt.is_mother = false;
    receipt.raised_lamports = quote_reserve;
    receipt.at_slot = Clock::get()?.slot;
    receipt.at_time = now;
    receipt.bump = ctx.bumps.launch_receipt;

    let config = &mut ctx.accounts.config;
    config.token_count = config.token_count.saturating_add(1);

    // Fixed launch fee of 0.01 SOL from the payer to the operations vault, placed last: if any earlier assertion rejects, the whole transaction rolls back atomically, so money can never be charged without a token being launched. The amount is a constant with no setter, and only launches registered through this program pay it, since anyone building a pool directly bypasses both the curve-fee share and the migration binding.



    //
    // This must be a System program CPI and cannot edit lamports directly: the payer is a System-owned account, this program does not own it, and editing the balance directly is rejected as instruction spent from the balance of an account it does not own (the first local regression on 2026-12-09 failed exactly this way).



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

