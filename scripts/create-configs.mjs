// 版本1（第六世界）建表脚本：只建两张 DBC config，不建池、不碰程序。
//
// 与版本0 的差别只有三处，全部由新合约的口径决定：
//   1) leftoverReceiver 指向**版本1 的 dev_vault PDA**（D4TodMoN…），不是版本0 的 2jXcC4SA…
//      —— 合约里 `create_mother_mint` 会现场核对这一项，指错就直接 LeftoverReceiverMismatch。
//   2) feeClaimer 指向版本1 的 config PDA（与版本0 同样的语义：曲线费的另一个收款方）。
//   3) 曲线参数沿用版本0 锁版数字（母 65/30/5、子 70/30/0、400 SOL、150bps、pct 30）。
//
// 幂等：密钥落盘在 FAIR_KEYS_DIR（默认 ~/.fair-keys-v1，与版本0 的 ~/.fair-keys 分开，
// 绝不复用同一把 key），链上已存在就跳过。
//
// 用法：
//   RPC=https://api.devnet.solana.com PAYER_KEY=<admin.json> CONFIRM=1 node scripts/create-configs.mjs
import fs from 'fs';
import os from 'os';
import path from 'path';
import BN from 'bn.js';
import { Connection, Keypair, PublicKey } from '@solana/web3.js';
import {
  buildCurve, TokenType, TokenDecimal, TokenAuthorityOption, BaseFeeMode, CollectFeeMode,
  MigrationOption, MigrationFeeOption, MigratedCollectFeeMode, DammV2DynamicFeeMode, DammV2BaseFeeMode,
  ActivationType, DynamicBondingCurveClient,
} from '@meteora-ag/dynamic-bonding-curve-sdk';

const RPC = process.env.RPC || 'https://api.devnet.solana.com';
const IS_MAINNET = /mainnet/i.test(RPC) || process.env.NETWORK === 'mainnet';
const FAIR_PROGRAM = new PublicKey(process.env.FAIR_PROGRAM || 'fairMPLfy3SzF2zXoM326YFg4K4dku3b79Nq44JJd7f');
const PAYER_KEY = process.env.PAYER_KEY || (IS_MAINNET ? '' : 'D:/flpwe3/flp-curve-lab/keys/admin.json');
const CONFIRM = Number(process.env.CONFIRM || 0);
const KEY_DIR = process.env.FAIR_KEYS_DIR || path.join(os.homedir(), '.fair-keys-v1');

if (IS_MAINNET) {
  const missing = ['RPC', 'PAYER_KEY'].filter((k) => !process.env[k]);
  if (missing.length) throw new Error(`mainnet 缺少必填环境变量，拒绝启动：${missing.join(', ')}`);
  if (/(flpwe3|flp-curve-lab)/i.test(PAYER_KEY) && process.env.ALLOW_TEST_KEY_ON_MAINNET !== '1') {
    throw new Error('mainnet 的 PAYER_KEY 指向测试目录（flpwe3 / flp-curve-lab），拒绝启动；测试热钥不得用于主网');
  }
}

const WSOL = new PublicKey('So11111111111111111111111111111111111111112');
const THR = new BN('400000000000'); // 整数 400 SOL
const PCT = 30;
const MOTHER = { leftover: 50_000_000, sqrt: new BN('310883011427408436'), swapBase: 650_000_000 };
const CHILD = { leftover: 0, sqrt: new BN('288677081979133727'), swapBase: 700_000_000 };

const pda = (s) => PublicKey.findProgramAddressSync([Buffer.from(s)], FAIR_PROGRAM)[0];
const CONFIG = pda('config');
const DEV_VAULT = pda('dev_vault');

const conn = new Connection(RPC, 'confirmed');
const client = new DynamicBondingCurveClient(conn, 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(PAYER_KEY, 'utf8'))));

fs.mkdirSync(KEY_DIR, { recursive: true });
function loadOrGen(name) {
  const f = path.join(KEY_DIR, name);
  if (fs.existsSync(f)) return Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(f, 'utf8'))));
  const kp = Keypair.generate();
  fs.writeFileSync(f, JSON.stringify(Array.from(kp.secretKey)));
  chmod600(f);
  return kp;
}
function chmod600(f) { try { fs.chmodSync(f, 0o600); } catch {} }

function curveFor(p) {
  const c = buildCurve({
    token: {
      tokenType: TokenType.Token2022, tokenBaseDecimal: TokenDecimal.SIX, tokenQuoteDecimal: 9,
      tokenAuthorityOption: TokenAuthorityOption.Immutable, totalTokenSupply: 1_000_000_000,
      leftover: p.leftover,
    },
    fee: {
      baseFeeParams: { baseFeeMode: BaseFeeMode.FeeSchedulerLinear,
        feeSchedulerParam: { startingFeeBps: 150, endingFeeBps: 150, numberOfPeriod: 0, totalDuration: 0 } },
      dynamicFeeEnabled: false, collectFeeMode: CollectFeeMode.QuoteToken,
      creatorTradingFeePercentage: 100, poolCreationFee: 0, enableFirstSwapWithMinFee: false,
    },
    migration: {
      migrationOption: MigrationOption.MET_DAMM_V2, migrationFeeOption: MigrationFeeOption.Customizable,
      migrationFee: { feePercentage: 0, creatorFeePercentage: 0 },
      migratedPoolFee: { collectFeeMode: MigratedCollectFeeMode.QuoteToken,
        dynamicFee: DammV2DynamicFeeMode.Disabled, poolFeeBps: 50, compoundingFeeBps: 0,
        baseFeeMode: DammV2BaseFeeMode.FeeTimeSchedulerLinear },
    },
    liquidityDistribution: {
      partnerPermanentLockedLiquidityPercentage: 0, partnerLiquidityPercentage: 0,
      creatorPermanentLockedLiquidityPercentage: 100, creatorLiquidityPercentage: 0,
    },
    lockedVesting: {
      totalLockedVestingAmount: 0, numberOfVestingPeriod: 0, cliffUnlockAmount: 0,
      totalVestingDuration: 0, cliffDurationFromMigrationTime: 0,
    },
    activationType: ActivationType.Timestamp,
    percentageSupplyOnMigration: PCT,
    migrationQuoteThreshold: 400,
  });
  c.sqrtStartPrice = p.sqrt;
  c.migrationQuoteThreshold = THR;
  return c;
}

async function send(tx, signers) {
  tx.feePayer = payer.publicKey;
  tx.recentBlockhash = (await conn.getLatestBlockhash('confirmed')).blockhash;
  tx.sign(...signers);
  const sig = await conn.sendRawTransaction(tx.serialize(), { skipPreflight: false, maxRetries: 3 });
  for (let i = 0; i < 90; i++) {
    const st = (await conn.getSignatureStatus(sig, { searchTransactionHistory: true }))?.value;
    if (st?.err) throw new Error('tx err ' + JSON.stringify(st.err) + ' ' + sig);
    if (st && (st.confirmationStatus === 'confirmed' || st.confirmationStatus === 'finalized')) return sig;
    await new Promise((r) => setTimeout(r, 1000));
  }
  throw new Error('timeout ' + sig);
}

const motherCfgKp = loadOrGen('v1-mother-config-keypair.json');
const childCfgKp = loadOrGen('v1-child-config-keypair.json');
const exists = async (pk) => !!(await conn.getAccountInfo(pk));

const plan = {
  program: FAIR_PROGRAM.toBase58(),
  configPda: CONFIG.toBase58(),
  devVault: DEV_VAULT.toBase58(),
  motherConfig: motherCfgKp.publicKey.toBase58(),
  childConfig: childCfgKp.publicKey.toBase58(),
  keyDir: KEY_DIR,
  thresholdLamports: THR.toString(),
  payer: payer.publicKey.toBase58(),
};
console.log('=== 版本1 建表计划 ===');
console.log(JSON.stringify(plan, null, 2));
fs.writeFileSync(path.join(KEY_DIR, 'plan-v1.json'), JSON.stringify(plan, null, 2));
if (!CONFIRM) { console.log('\nDRY-RUN：未发交易。确认后加 CONFIRM=1 重跑。'); process.exit(0); }

for (const [tag, kp, p] of [['mother', motherCfgKp, MOTHER], ['child', childCfgKp, CHILD]]) {
  if (await exists(kp.publicKey)) { console.log(`createConfig(${tag}) SKIP exists ${kp.publicKey.toBase58()}`); continue; }
  const tx = await client.partner.createConfig({
    ...curveFor(p), config: kp.publicKey,
    feeClaimer: CONFIG, leftoverReceiver: DEV_VAULT, quoteMint: WSOL, payer: payer.publicKey,
  });
  console.log(`createConfig(${tag})`, (await send(tx, [payer, kp])).slice(0, 16));
}

// 建完即核：这些字段就是合约 `verify_curve_pool` 与 `create_mother_mint` 会逐项比对的那些。
for (const [tag, kp, p] of [['mother', motherCfgKp, MOTHER], ['child', childCfgKp, CHILD]]) {
  const pc = await client.state.getPoolConfig(kp.publicKey);
  const RAW = 1_000_000;
  const head = `ASSERT[${tag}]`;
  const checks = [
    ['threshold==400 SOL', Number(pc.migrationQuoteThreshold.toString()) === 400_000_000_000],
    ['leftoverReceiver==v1 dev_vault', pc.leftoverReceiver.equals(DEV_VAULT)],
    ['feeClaimer==v1 config PDA', pc.feeClaimer.equals(CONFIG)],
    ['quoteMint==WSOL', pc.quoteMint.equals(WSOL)],
    [`swapBase≈${p.swapBase}M`, Math.abs(Number(pc.swapBaseAmount.toString()) - p.swapBase * RAW) <= 2 * RAW],
    ['pct 30 → migrationBase≈300M', Math.abs(Number(pc.migrationBaseThreshold.toString()) - 300_000_000 * RAW) <= 2 * RAW],
    ['fee==150bps', Number(pc.poolFees.baseFee.cliffFeeNumerator.toString()) / 100000 === 150],
    ['creatorTradingFee==100', Number(pc.creatorTradingFeePercentage) === 100],
  ];
  for (const [n, ok] of checks) console.log(`${head} ${ok ? 'PASS' : 'FAIL'} ${n}`);
  console.log(`${head} keys: ${Object.keys(pc).filter((k) => /supply|leftover|authority|migration/i.test(k)).join(', ')}`);
  console.log(`${head} supply-ish: ${JSON.stringify(Object.fromEntries(Object.keys(pc)
    .filter((k) => /supply|leftover/i.test(k))
    .map((k) => [k, String(pc[k])])))}`);
}

const out = { ...plan, motherConfig: motherCfgKp.publicKey.toBase58(), childConfig: childCfgKp.publicKey.toBase58(),
  at: new Date().toISOString() };
fs.writeFileSync(path.join(KEY_DIR, 'result-v1.json'), JSON.stringify(out, null, 2));
console.log('DONE');
