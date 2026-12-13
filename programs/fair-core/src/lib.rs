//! FAIR 平台核心程序（第六世界）。
//!
//! 设计依据：`设计清单.docx`。硬口径：
//! - 除 WSOL_MINT 与自有金库/自有 PDA 外，程序内不出现任何外部地址字面量；
//! - 母子币总量各 10 亿，由曲线程序在建池指令里一次性铸满，本程序只认 mint、不铸币；
//! - 税率、分账比例、预留比例全部写死，无 setter；
//! - 外部程序（DBC / DAMM / 第三方出口）一律经白名单账户引入，运行期只读白名单。

use anchor_lang::prelude::*;

declare_id!("fairMPLfy3SzF2zXoM326YFg4K4dku3b79Nq44JJd7f");

pub mod constants;
pub mod errors;
pub mod instructions;
pub mod state;
pub mod utils;

use instructions::*;
use state::ExitMode;

#[program]
pub mod fair_core {
    use super::*;

    // ---------- 管理 ----------
    pub fn initialize_config(ctx: Context<InitializeConfig>, args: InitConfigArgs) -> Result<()> {
        instructions::admin::initialize_config(ctx, args)
    }

    pub fn propose_admin(ctx: Context<AdminOnly>, new_admin: Pubkey) -> Result<()> {
        instructions::admin::propose_admin(ctx, new_admin)
    }

    pub fn accept_admin(ctx: Context<AcceptAdmin>) -> Result<()> {
        instructions::admin::accept_admin(ctx)
    }

    pub fn set_dividend_authority(
        ctx: Context<AdminOnly>,
        new_authority: Pubkey,
    ) -> Result<()> {
        instructions::admin::set_dividend_authority(ctx, new_authority)
    }

    pub fn set_ops_owner(ctx: Context<AdminOnly>, new_owner: Pubkey) -> Result<()> {
        instructions::admin::set_ops_owner(ctx, new_owner)
    }

    pub fn set_paused(ctx: Context<AdminOnly>, paused: bool) -> Result<()> {
        instructions::admin::set_paused(ctx, paused)
    }

    pub fn set_ops(ctx: Context<AdminOnly>, new_ops: Pubkey) -> Result<()> {
        instructions::admin::set_ops(ctx, new_ops)
    }

    // ---------- 铸造 ----------
    pub fn create_mother_mint(ctx: Context<CreateMotherMint>, meta: TokenMeta) -> Result<()> {
        instructions::mint::create_mother_mint(ctx, meta)
    }

    pub fn create_child_token(
        ctx: Context<CreateChildToken>,
        meta: TokenMeta,
        exit_mode: ExitMode,
        exit_program: Pubkey,
        exit_data_hash: [u8; 32],
    ) -> Result<()> {
        instructions::mint::create_child_token(ctx, meta, exit_mode, exit_program, exit_data_hash)
    }

    // ---------- 白名单 ----------
    pub fn allow_curve(ctx: Context<AllowCurve>, args: AllowCurveArgs) -> Result<()> {
        instructions::whitelist::allow_curve(ctx, args)
    }

    pub fn set_curve_active(ctx: Context<ToggleCurve>, active: bool) -> Result<()> {
        instructions::whitelist::set_curve_active(ctx, active)
    }

    pub fn allow_damm(ctx: Context<AllowDamm>, args: AllowDammArgs) -> Result<()> {
        instructions::whitelist::allow_damm(ctx, args)
    }

    pub fn set_damm_active(ctx: Context<ToggleDamm>, active: bool) -> Result<()> {
        instructions::whitelist::set_damm_active(ctx, active)
    }

    /// External 出口登记：每枚收款地址一条记录，PDA 由地址派生。
    pub fn allow_exit(ctx: Context<AllowExit>, args: AllowExitArgs) -> Result<()> {
        instructions::whitelist::allow_exit(ctx, args)
    }

    pub fn set_exit_active(ctx: Context<ToggleExit>, active: bool) -> Result<()> {
        instructions::whitelist::set_exit_active(ctx, active)
    }

    // ---------- 分账 ----------
    /// 从曲线池里把 creator 那 80% 手续费领进 TokenConfig，再分账。
    /// 没有这一条，曲线期的钱永远躺在池子里——creator 是 TokenConfig PDA，只有本程序签得出。
    pub fn claim_curve_fees(ctx: Context<ClaimCurveFees>) -> Result<()> {
        instructions::fees::claim_curve_fees(ctx)
    }

    pub fn split_mother_fees(ctx: Context<SplitMotherFees>) -> Result<()> {
        instructions::fees::split_mother_fees(ctx)
    }

    pub fn split_child_fees(ctx: Context<SplitChildFees>) -> Result<()> {
        instructions::fees::split_child_fees(ctx)
    }

    // ---------- 金库 ----------
    pub fn harvest_dev_vesting(ctx: Context<HarvestDevVesting>) -> Result<()> {
        instructions::vaults::harvest_dev_vesting(ctx)
    }

    pub fn sweep_ops_vault(ctx: Context<SweepOpsVault>) -> Result<()> {
        instructions::vaults::sweep_ops_vault(ctx)
    }

    // ---------- 分红 ----------
    pub fn create_dividend_round(
        ctx: Context<CreateDividendRound>,
        round_id: u64,
        root: [u8; 32],
        total: u64,
        snapshot_slot: u64,
    ) -> Result<()> {
        instructions::dividend::create_dividend_round(ctx, round_id, root, total, snapshot_slot)
    }

    pub fn claim_dividend(
        ctx: Context<ClaimDividend>,
        round_id: u64,
        amount: u64,
        proof: Vec<[u8; 32]>,
    ) -> Result<()> {
        instructions::dividend::claim_dividend(ctx, round_id, amount, proof)
    }

    pub fn close_round(ctx: Context<CloseRound>, round_id: u64) -> Result<()> {
        instructions::dividend::close_round(ctx, round_id)
    }

    // ---------- 曲线与迁移 ----------
    pub fn bind_pool(ctx: Context<BindPool>) -> Result<()> {
        instructions::curve::bind_pool(ctx)
    }

    // ---------- 自拼 AMM 指令 ----------
    pub fn burn_buyback(ctx: Context<BurnBuyback>, min_fair_out: u64) -> Result<()> {
        instructions::exec::burn_buyback(ctx, min_fair_out)
    }

    pub fn add_liquidity_vault(
        ctx: Context<AddLiquidityVault>,
        sol_amount: u64,
        liquidity_delta: u128,
        token_a_max: u64,
        token_b_max: u64,
        min_fair_out: u64,
    ) -> Result<()> {
        instructions::exec::add_liquidity_vault(
            ctx,
            sol_amount,
            liquidity_delta,
            token_a_max,
            token_b_max,
            min_fair_out,
        )
    }

    pub fn claim_pool_fee(ctx: Context<ClaimPoolFee>) -> Result<()> {
        instructions::exec::claim_pool_fee(ctx)
    }
}
