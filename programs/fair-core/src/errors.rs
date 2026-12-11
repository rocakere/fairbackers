use anchor_lang::prelude::*;

#[error_code]
pub enum FairError {
    #[msg("caller is not admin")]
    Unauthorized,
    #[msg("no pending admin")]
    NoPendingAdmin,
    #[msg("config is paused")]
    Paused,
    #[msg("config already initialized")]
    AlreadyInitialized,

    #[msg("mother mint not created yet")]
    MotherMintMissing,
    #[msg("mother mint already created")]
    MotherMintExists,
    #[msg("token config already exists for this mint")]
    TokenConfigExists,
    #[msg("token config not found")]
    TokenConfigMissing,
    #[msg("exit route already locked")]
    ExitLocked,
    #[msg("exit data hash mismatch")]
    ExitDataHashMismatch,
    #[msg("invalid exit mode for this token")]
    InvalidExitMode,
    #[msg("exit mode not configured")]
    ExitNotConfigured,

    #[msg("curve whitelist entry inactive")]
    CurveNotAllowed,
    #[msg("damm whitelist entry inactive")]
    DammNotAllowed,
    #[msg("dbc program mismatch")]
    DbcProgramMismatch,
    #[msg("dbc config mismatch")]
    DbcConfigMismatch,
    #[msg("curve account owner mismatch")]
    CurveOwnerMismatch,
    #[msg("target curve config fee does not match the protocol fee")]
    CurveFeeMismatch,
    #[msg("curve shape mismatch")]
    CurveShapeMismatch,
    #[msg("pool mint ordering violated")]
    PoolSortViolation,
    #[msg("mint supply is not the platform total supply")]
    SupplyMismatch,
    #[msg("mint authority or freeze authority is still live")]
    MintNotImmutable,
    #[msg("leftover receiver is not this program's dev vault")]
    LeftoverReceiverMismatch,
    #[msg("launch already recorded")]
    LaunchAlreadyRecorded,
    #[msg("launch not recorded")]
    LaunchNotRecorded,
    #[msg("pool not bound yet")]
    PoolNotBound,
    #[msg("pool already bound")]
    PoolAlreadyBound,

    #[msg("nothing to split")]
    NothingToSplit,
    #[msg("below auto-execute threshold")]
    BelowThreshold,
    #[msg("vault destination mismatch")]
    VaultMismatch,
    #[msg("insufficient vault balance")]
    InsufficientVaultBalance,
    #[msg("sol transfer failed")]
    TransferFailed,

    #[msg("dev vesting not started")]
    VestingNotStarted,
    #[msg("dev vesting nothing claimable")]
    VestingNothingClaimable,

    #[msg("dividend round closed")]
    RoundClosed,
    #[msg("dividend round not found")]
    RoundNotFound,
    #[msg("dividend already claimed")]
    AlreadyClaimed,
    #[msg("invalid merkle proof")]
    InvalidProof,
    #[msg("round over-claimed")]
    RoundOverClaimed,
    #[msg("amount exceeds round total")]
    AmountTooLarge,

    #[msg("arithmetic overflow")]
    MathOverflow,
    #[msg("invalid parameter")]
    InvalidParameter,
    #[msg("unsupported account version")]
    UnsupportedVersion,
    #[msg("position does not belong to this pool/nft")]
    InvalidPosition,
    #[msg("only the original pool creator can register this token")]
    NotPoolCreator,
    #[msg("damm pool fee does not match the protocol post fee")]
    DammFeeMismatch,
    #[msg("damm config is public: anyone could pre-create the migration pool")]
    DammConfigIsPublic,
    #[msg("damm config is not the one recorded by allow_damm")]
    DammConfigMismatch,
    #[msg("damm config pool_creator_authority is not this DBC program's pool_authority")]
    DammConfigAuthorityMismatch,
}
