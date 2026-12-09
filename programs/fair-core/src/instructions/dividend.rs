use anchor_lang::prelude::*;
use anchor_lang::solana_program::keccak;

use crate::constants::*;
use crate::errors::FairError;
use crate::state::{Config, DividendClaim, DividendRound};
use crate::utils::move_lamports;

/// 叶子：keccak256(0x00 || claimant || amount_le)
pub fn leaf_hash(claimant: &Pubkey, amount: u64) -> [u8; 32] {
    let mut buf = [0u8; 41];
    buf[0] = 0;
    buf[1..33].copy_from_slice(claimant.as_ref());
    buf[33..41].copy_from_slice(&amount.to_le_bytes());
    keccak::hashv(&[&buf]).0
}

/// 节点：keccak256(0x01 || min || max)，排序后拼接，防第二原像。
pub fn node_hash(a: [u8; 32], b: [u8; 32]) -> [u8; 32] {
    let (x, y) = if a <= b { (a, b) } else { (b, a) };
    keccak::hashv(&[&[1u8], &x, &y]).0
}

pub fn verify_proof(
    root: [u8; 32],
    claimant: &Pubkey,
    amount: u64,
    proof: &[[u8; 32]],
) -> bool {
    if proof.len() > MAX_PROOF_LEN {
        return false;
    }
    let mut h = leaf_hash(claimant, amount);
    for p in proof {
        h = node_hash(h, *p);
    }
    h == root
}

#[derive(Accounts)]
#[instruction(round_id: u64, root: [u8; 32], total: u64, snapshot_slot: u64)]
pub struct CreateDividendRound<'info> {
    #[account(mut)]
    pub dividend_authority: Signer<'info>,

    #[account(
        mut,
        seeds = [CONFIG_SEED],
        bump = config.bump,
        constraint = config.dividend_authority == dividend_authority.key() @ FairError::Unauthorized
    )]
    pub config: Account<'info, Config>,

    /// CHECK: 分红金库
    #[account(mut, address = config.dividend_vault @ FairError::VaultMismatch)]
    pub dividend_vault: UncheckedAccount<'info>,

    #[account(
        init,
        payer = dividend_authority,
        space = 8 + DividendRound::INIT_SPACE,
        seeds = [DIVIDEND_ROUND_SEED, &round_id.to_le_bytes()],
        bump
    )]
    pub round: Account<'info, DividendRound>,

    pub system_program: Program<'info, System>,
}

pub fn create_dividend_round(
    ctx: Context<CreateDividendRound>,
    round_id: u64,
    root: [u8; 32],
    total: u64,
    snapshot_slot: u64,
) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    require!(total > 0, FairError::InvalidParameter);
    require!(root != [0u8; 32], FairError::InvalidParameter);
    // 额度口径沿用版本0：不足 20 SOL 不开轮（摊到每个地址还不够租金），单轮最多 200 SOL。
    require!(total >= DIVIDEND_MIN_LAMPORTS, FairError::BelowThreshold);
    require!(total <= DIVIDEND_MAX_LAMPORTS, FairError::AmountTooLarge);

    // 金库只有一份钱。本轮额度必须叠在「已开轮、还没被领走」的额度之上：
    // 只比 `vault.lamports() >= total` 的话，200 SOL 的金库能连着开 10 轮各 200 SOL
    // 全部通过，承诺 2000、实际只能兑付 200。版本0 用的就是 config 里这一个 outstanding，
    // 这里照搬：开轮加、领取减、封轮把未领部分退回来。
    let promised = ctx
        .accounts
        .config
        .dividend_outstanding
        .checked_add(total)
        .ok_or(FairError::AmountTooLarge)?;
    let vault = ctx.accounts.dividend_vault.to_account_info();
    require!(
        vault.lamports() >= promised,
        FairError::InsufficientVaultBalance
    );

    // 钱不再预转进 round：round 是本程序持有的 PDA（带 data），而系统转账的 destination
    // 必须是无 data 的账户，转不进去。改成「开轮只记账、领取时由金库直接付给申领人」，
    // 每轮额度用 total_lamports 锁死，同一笔钱不会被两轮重复分配。
    let (vault_key, _) = Pubkey::find_program_address(&[DIVIDEND_VAULT_SEED], &crate::ID);
    require_keys_eq!(vault_key, ctx.accounts.dividend_vault.key(), FairError::VaultMismatch);

    let r = &mut ctx.accounts.round;
    r.id = round_id;
    r.root = root;
    r.total_lamports = total;
    r.claimed_lamports = 0;
    r.snapshot_slot = snapshot_slot;
    r.created_at = Clock::get()?.unix_timestamp;
    r.closed = false;
    r.bump = ctx.bumps.round;

    ctx.accounts.config.dividend_outstanding = promised;

    emit!(RoundCreated {
        round_id,
        total,
        root,
        snapshot_slot,
    });
    Ok(())
}

#[derive(Accounts)]
#[instruction(round_id: u64, amount: u64)]
pub struct ClaimDividend<'info> {
    #[account(mut)]
    pub claimant: Signer<'info>,

    /// 急停要覆盖领取：paused 时不能再领。
    #[account(mut, seeds = [CONFIG_SEED], bump = config.bump)]
    pub config: Account<'info, Config>,

    #[account(
        mut,
        seeds = [DIVIDEND_ROUND_SEED, &round_id.to_le_bytes()],
        bump = round.bump,
        constraint = !round.closed @ FairError::RoundClosed
    )]
    pub round: Account<'info, DividendRound>,

    /// 领取记录。
    ///
    /// 用 `init_if_needed` 而不是 `init`：`init` 下第二次领取会被 Anchor 以
    /// 「account already in use」（custom 0）拒掉，负例只能拿这个不相关的错误凑通过，
    /// 真正的 AlreadyClaimed(6036) 永远不会出现。改成 init_if_needed 后由下面第一行
    /// 显式判定「已经领过」，错误码才是 6036。
    #[account(
        init_if_needed,
        payer = claimant,
        space = 8 + DividendClaim::INIT_SPACE,
        seeds = [DIVIDEND_CLAIM_SEED, &round_id.to_le_bytes(), claimant.key().as_ref()],
        bump
    )]
    pub claim_record: Account<'info, DividendClaim>,

    /// CHECK: 分红金库（System-owned 零数据 PDA），由系统程序以它的签名把钱付给申领人。
    #[account(mut)]
    pub dividend_vault: UncheckedAccount<'info>,

    pub system_program: Program<'info, System>,
}

pub fn claim_dividend(
    ctx: Context<ClaimDividend>,
    round_id: u64,
    amount: u64,
    proof: Vec<[u8; 32]>,
) -> Result<()> {
    let round = &ctx.accounts.round;
    require!(!ctx.accounts.config.paused, FairError::Paused);
    // 领取记录 amount > 0 就是「这一轮已经领过」：init_if_needed 新建的记录是零值。
    // 放在 proof 校验之前，重复领取的失败原因稳定是 AlreadyClaimed。
    require!(ctx.accounts.claim_record.amount == 0, FairError::AlreadyClaimed);
    require!(amount > 0, FairError::InvalidParameter);
    require!(
        round.claimed_lamports.saturating_add(amount) <= round.total_lamports,
        FairError::RoundOverClaimed
    );
    require!(
        verify_proof(round.root, &ctx.accounts.claimant.key(), amount, &proof),
        FairError::InvalidProof
    );

    // 钱在金库里，不在这轮账户上：先确认金库余额能覆盖本轮剩余待发。
    let (vault_key, vault_bump) = Pubkey::find_program_address(&[DIVIDEND_VAULT_SEED], &crate::ID);
    require_keys_eq!(vault_key, ctx.accounts.dividend_vault.key(), FairError::VaultMismatch);
    let remaining = round.total_lamports.saturating_sub(round.claimed_lamports);
    require!(amount <= remaining, FairError::AmountTooLarge);
    let vault_info = ctx.accounts.dividend_vault.to_account_info();
    require!(
        vault_info.lamports() >= amount,
        FairError::InsufficientVaultBalance
    );

    // 金库是 System-owned 零数据 PDA，只能走系统转账并用它的签名；
    // 申领人（钱包）无 data，是合法 destination。
    let seeds: &[&[u8]] = &[DIVIDEND_VAULT_SEED, &[vault_bump]];
    anchor_lang::solana_program::program::invoke_signed(
        &anchor_lang::solana_program::system_instruction::transfer(
            &vault_key,
            &ctx.accounts.claimant.key(),
            amount,
        ),
        &[
            vault_info.clone(),
            ctx.accounts.claimant.to_account_info(),
            ctx.accounts.system_program.to_account_info(),
        ],
        &[seeds],
    )?;

    let rec = &mut ctx.accounts.claim_record;
    rec.round_id = round_id;
    rec.claimant = ctx.accounts.claimant.key();
    rec.amount = amount;
    rec.bump = ctx.bumps.claim_record;

    let round = &mut ctx.accounts.round;
    round.claimed_lamports = round.claimed_lamports.saturating_add(amount);
    // 这一笔从「已承诺」挪到「已兑现」。checked 同上：扣穿了就是账本坏了，不能静默夹 0。
    ctx.accounts.config.dividend_outstanding = ctx
        .accounts
        .config
        .dividend_outstanding
        .checked_sub(amount)
        .ok_or(FairError::MathOverflow)?;

    emit!(DividendClaimed {
        round_id,
        claimant: rec.claimant,
        amount,
    });
    Ok(())
}

#[derive(Accounts)]
#[instruction(round_id: u64)]
pub struct CloseRound<'info> {
    #[account(mut)]
    pub dividend_authority: Signer<'info>,

    #[account(
        mut,
        seeds = [CONFIG_SEED],
        bump = config.bump,
        constraint = config.dividend_authority == dividend_authority.key() @ FairError::Unauthorized
    )]
    pub config: Account<'info, Config>,

    /// CHECK: 分红金库
    #[account(mut, address = config.dividend_vault @ FairError::VaultMismatch)]
    pub dividend_vault: UncheckedAccount<'info>,

    #[account(
        mut,
        seeds = [DIVIDEND_ROUND_SEED, &round_id.to_le_bytes()],
        bump = round.bump,
        // 只能封一次：outstanding 是按「未领部分」扣的，重复封会把这本账扣穿。
        constraint = !round.closed @ FairError::RoundClosed
    )]
    pub round: Account<'info, DividendRound>,
}

/// 封轮：钱一直在金库里，所以这一步不搬金库的钱，只把这一轮封死：
/// 置 closed 后不能再领（`!round.closed` 约束）；仍挂在 round 账户上的多余租金退回金库。
/// 名字保留 `close_round` 是为了不动 ABI，语义是「封轮 + 退多余额」，不销毁 round 账户
/// （历史轮次还要给前端和审计读）。
pub fn close_round(ctx: Context<CloseRound>, _round_id: u64) -> Result<()> {
    require!(!ctx.accounts.config.paused, FairError::Paused);
    let round_info = ctx.accounts.round.to_account_info();
    let rent = Rent::get()?.minimum_balance(round_info.data_len());
    let refund = round_info.lamports().saturating_sub(rent);
    let unclaimed = ctx
        .accounts
        .round
        .total_lamports
        .saturating_sub(ctx.accounts.round.claimed_lamports);
    if refund > 0 {
        move_lamports(
            &round_info,
            &ctx.accounts.dividend_vault.to_account_info(),
            refund,
        )?;
    }

    ctx.accounts.round.closed = true;
    // 没被领走的那部分从「已承诺」里撤出，金库里的钱重新变回可用余额。
    // 注意这不是「退款」：钱从没离开金库，只是这条承诺作废。事件里两者分开记，
    // 否则审计对账时会把 `refunded` 当成真的搬过钱。
    //
    // 扣减用 checked 而不是 saturating：本账本上的每一分都是「开轮时加、领取时减、
    // 封轮时退」，任何一次减到负数都说明前两步的对账逻辑坏了 —— 静默夹成 0 会把
    // 多扣一次、重复扣一次的 bug 一起吞掉，事后只能靠余额反推。
    ctx.accounts.config.dividend_outstanding = ctx
        .accounts
        .config
        .dividend_outstanding
        .checked_sub(unclaimed)
        .ok_or(FairError::MathOverflow)?;
    emit!(RoundClosed {
        round_id: ctx.accounts.round.id,
        refunded: refund,
        unclaimed_released: unclaimed,
    });
    Ok(())
}

#[event]
pub struct RoundCreated {
    pub round_id: u64,
    pub total: u64,
    pub root: [u8; 32],
    pub snapshot_slot: u64,
}

#[event]
pub struct DividendClaimed {
    pub round_id: u64,
    pub claimant: Pubkey,
    pub amount: u64,
}

#[event]
pub struct RoundClosed {
    pub round_id: u64,
    /// 真的从 round 账户搬回金库的 lamports（只可能是多挂的租金）。
    pub refunded: u64,
    /// 未领额度作废：钱一直在金库里没动过，只是这条承诺被撤回。
    pub unclaimed_released: u64,
}
