// 版本1 发母币：initialize_config → allow_damm → allow_curve(母表) → createPool → transferPoolCreator → create_mother_mint
//
// 只做母币这一条线；子币由网页端/k e eper 的发射登记腿负责。
// 每一步都先读链判「已做过」再跳过，所以中断后重跑是安全的。
//
// 用法：
//   RPC=https://api.devnet.solana.com PAYER_KEY=D:/flpwe3/flp-curve-lab/keys/admin.json \
//   DAMM_CONFIG=A8gMrEPJkacWkcb3DGwtJwTe16HktSEfvwtuDh2MCtck \
//   MOTHER_NAME=FAIR MOTHER_SYMBOL=FAIR MOTHER_URI=https://arweave.net/… \
//   DEV_BENEFICIARY=<收款人> OPS_OWNER=<多签> DIVIDEND_AUTHORITY=<冷钱包> \
//   CONFIRM=1 node scripts/bootstrap-mother.mjs
import fs from 'fs';
import os from 'os';
import path from 'path';
import BN from 'bn.js';
import * as anchorPkg from '@coral-xyz/anchor';
import { Connection, Keypair, PublicKey, SystemProgram } from '@solana/web3.js';
import { TOKEN_2022_PROGRAM_ID } from '@solana/spl-token';
import { DynamicBondingCurveClient } from '@meteora-ag/dynamic-bonding-curve-sdk';

const anchor = anchorPkg.default ?? anchorPkg;
const RPC = process.env.RPC || 'https://api.devnet.solana.com';
// 主网不允许任何默认值：跑错网络、用测试热钥当主网 admin，都是无法回滚的事故。
const IS_MAINNET = /mainnet/i.test(RPC) || process.env.NETWORK === 'mainnet';
const PAYER_KEY = process.env.PAYER_KEY || (IS_MAINNET ? '' : 'D:/flpwe3/flp-curve-lab/keys/admin.json');
const DAMM_CONFIG_STR = process.env.DAMM_CONFIG || '';
const DAMM_PROGRAM = new PublicKey(process.env.DAMM_PROGRAM || 'cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const DBC_PROGRAM = new PublicKey(process.env.DBC_PROGRAM || 'dbcij3LWUppWqq96dh6gJWwBifmcGfLSB5D4DuSMaqN');
const CONFIRM = Number(process.env.CONFIRM || 0);
const KEY_DIR = process.env.FAIR_KEYS_DIR || path.join(os.homedir(), '.fair-keys-v1');
const MOTHER_TABLE = new PublicKey(process.env.DBC_MOTHER_CONFIG || '');   // 已在 create-configs 建好的母表
const MOTHER_NAME = process.env.MOTHER_NAME || 'FAIR';
const MOTHER_SYMBOL = process.env.MOTHER_SYMBOL || 'FAIR';
const MOTHER_URI = process.env.MOTHER_URI || '';
const WSOL = new PublicKey('So11111111111111111111111111111111111111112');

if (IS_MAINNET) {
  const required = ['RPC', 'PAYER_KEY', 'DAMM_CONFIG', 'DBC_MOTHER_CONFIG',
    'DEV_BENEFICIARY', 'OPS_OWNER', 'DIVIDEND_AUTHORITY', 'MOTHER_URI'];
  const missing = required.filter((k) => !process.env[k]);
  if (missing.length) throw new Error(`mainnet 缺少必填环境变量，拒绝启动：${missing.join(', ')}`);
  if (/(flpwe3|flp-curve-lab)/i.test(PAYER_KEY) && process.env.ALLOW_TEST_KEY_ON_MAINNET !== '1') {
    throw new Error('mainnet 的 PAYER_KEY 指向测试目录（flpwe3 / flp-curve-lab），拒绝启动；'
      + '测试热钥不得用于主网。确需复现请显式设 ALLOW_TEST_KEY_ON_MAINNET=1');
  }
}

if (!DAMM_CONFIG_STR) throw new Error('missing env DAMM_CONFIG');
if (!process.env.DBC_MOTHER_CONFIG) throw new Error('missing env DBC_MOTHER_CONFIG（create-configs 建出的母表）');
const DAMM_CONFIG = new PublicKey(DAMM_CONFIG_STR);

const conn = new Connection(RPC, 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(PAYER_KEY, 'utf8'))));
const dbc = new DynamicBondingCurveClient(conn, 'confirmed');

const idl = JSON.parse(fs.readFileSync(new URL('../target/idl/fair_core.json', import.meta.url), 'utf8'));
const fairId = new PublicKey(idl.address);
const provider = new anchor.AnchorProvider(conn, new anchor.Wallet(payer), { commitment: 'confirmed' });
provider.sendAndConfirm = async (tx, signers = []) => {
  if (!tx.recentBlockhash) tx.recentBlockhash = (await conn.getLatestBlockhash()).blockhash;
  tx.feePayer = payer.publicKey;
  tx.partialSign(payer, ...signers);
  const sig = await conn.sendRawTransaction(tx.serialize(), { skipPreflight: false, maxRetries: 5 });
  for (let i = 0; i < 90; i++) {
    const st = (await conn.getSignatureStatuses([sig])).value[0];
    if (st?.err) throw new Error('tx err ' + JSON.stringify(st.err) + ' ' + sig);
    if (st && (st.confirmationStatus === 'confirmed' || st.confirmationStatus === 'finalized')) return sig;
    await new Promise((r) => setTimeout(r, 1200));
  }
  throw new Error('unconfirmed ' + sig);
};
const fair = new anchor.Program(idl, provider);

const pda = (seeds, prog = fairId) => PublicKey.findProgramAddressSync(seeds, prog)[0];
const CONFIG = pda([Buffer.from('config')]);
const DEV_VAULT = pda([Buffer.from('dev_vault')]);
const allowedCurve = pda([Buffer.from('allowed_curve'), DBC_PROGRAM.toBuffer(), MOTHER_TABLE.toBuffer()]);
const allowedDamm = pda([Buffer.from('allowed_damm'), DAMM_PROGRAM.toBuffer()]);
const tokenConfig = (mint) => pda([Buffer.from('token_config'), mint.toBuffer()]);
const receipt = (mint) => pda([Buffer.from('launch_receipt'), mint.toBuffer()]);

fs.mkdirSync(KEY_DIR, { recursive: true });
function loadOrGen(name) {
  const f = path.join(KEY_DIR, name);
  if (fs.existsSync(f)) return Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(f, 'utf8'))));
  const kp = Keypair.generate();
  fs.writeFileSync(f, JSON.stringify(Array.from(kp.secretKey)));
  try { fs.chmodSync(f, 0o600); } catch {}
  return kp;
}
// 磨号池的 …fair 后缀密钥可通过 MINT_KEYPAIR 指定；没指定就生成一把新的（后缀不重要）。
const mintKp = process.env.MINT_KEYPAIR
  ? Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(process.env.MINT_KEYPAIR, 'utf8'))))
  : loadOrGen('v1-mother-mint-keypair.json');

const exists = async (pk) => !!(await conn.getAccountInfo(pk));
const fixed = (s, n) => { const o = new Array(n).fill(0); for (let i = 0; i < Math.min(s.length, n); i++) o[i] = s.charCodeAt(i); return o; };

// 合约现在两种 mint 顺序都认（DBC 建池恒为 [seed, config, baseMint, WSOL]，不排序），
// sort_desc 退化成 ABI 兼容字段，填什么都行；这里仍按实际大小关系填，留个可读的记录。
const sortDesc = mintKp.publicKey.toBuffer().compare(WSOL.toBuffer()) > 0;

console.log(JSON.stringify({
  program: fairId.toBase58(), config: CONFIG.toBase58(), devVault: DEV_VAULT.toBase58(),
  motherTable: MOTHER_TABLE.toBase58(), motherMint: mintKp.publicKey.toBase58(),
  sortDesc, payer: payer.publicKey.toBase58(),
}, null, 2));

if (!CONFIRM) { console.log('\nDRY-RUN：未发交易。核对后加 CONFIRM=1。'); process.exit(0); }
const cfg0 = await conn.getAccountInfo(CONFIG);

// 1 initialize_config
if (cfg0) console.log('1 initialize_config SKIP exists');
else {
  const args = {
    devBeneficiary: new PublicKey(process.env.DEV_BENEFICIARY || payer.publicKey.toBase58()),
    opsOwner: new PublicKey(process.env.OPS_OWNER || payer.publicKey.toBase58()),
    dividendAuthority: new PublicKey(process.env.DIVIDEND_AUTHORITY || payer.publicKey.toBase58()),
  };
  await provider.sendAndConfirm(await fair.methods.initializeConfig(args).accounts({
    admin: payer.publicKey, config: CONFIG,
    // 新增：程序本体 + ProgramData，合约用它确认 admin 就是升级权限持有人（防抢跑）
    program: fairId,
    programData: PublicKey.findProgramAddressSync(
      [fairId.toBuffer()],
      new PublicKey('BPFLoaderUpgradeab1e11111111111111111111111'),
    )[0],
    burnVault: pda([Buffer.from('burn_vault')]),
    dividendVault: pda([Buffer.from('dividend_vault')]), liqVault: pda([Buffer.from('liq_vault')]),
    opsVault: pda([Buffer.from('ops_vault')]),
    devVault: DEV_VAULT, systemProgram: SystemProgram.programId,
  }).transaction(), []);
  console.log('1 initialize_config OK');
}

// 2 allow_damm（迁移配置必须一起登记：bind_pool 用它派生「唯一的迁移目标池」）
if (await exists(allowedDamm)) console.log('2 allow_damm SKIP exists');
else {
  await provider.sendAndConfirm(await fair.methods.allowDamm().accounts({
    admin: payer.publicKey, config: CONFIG, dammProgram: DAMM_PROGRAM,
    dammMigrationConfig: DAMM_CONFIG,
    allowedDamm, systemProgram: SystemProgram.programId,
  }).transaction(), []);
  console.log('2 allow_damm OK');
}

// 3 allow_curve（母表）——偏移就是合约里的 DEFAULT_*，这里显式写出来，表变了也不用改代码。
// cfgFeeOff = 104：2026-12-09 读本地母表原始 data 逐字节定位，cliff_fee_numerator（u64，
// 1e9 记 100%，此表 150bps → 15,000,000）唯一落在 104；同法交叉验证过 threshold@264、
// supply@344，与既有常量一致。allow_curve 会当场读这个位置与 150bps 比对，不符直接拒。
const CFG_FEE_OFF = 104;
if (await exists(allowedCurve)) console.log('3 allow_curve SKIP exists');
else {
  await provider.sendAndConfirm(await fair.methods.allowCurve({
    poolSeed: fixed('pool', 8), poolSeedLen: 4, sortDesc,
    poolConfigOff: 72, poolCreatorOff: 104, poolBaseMintOff: 136,
    poolBaseReserveOff: 232, poolQuoteReserveOff: 240,
    cfgLeftoverOff: 72, cfgThresholdOff: 264, cfgSupplyOff: 344,
    cfgFeeOff: CFG_FEE_OFF,
  }).accounts({
    admin: payer.publicKey, config: CONFIG, dbcProgram: DBC_PROGRAM, dbcConfig: MOTHER_TABLE,
    allowedCurve, systemProgram: SystemProgram.programId,
  }).transaction(), []);
  console.log('3 allow_curve OK');
}

// 4 createPool（mint 由它一次性铸满 10 亿；不可先建 mint 再建池）
const pool = PublicKey.findProgramAddressSync(
  [Buffer.from('pool'), MOTHER_TABLE.toBuffer(), mintKp.publicKey.toBuffer(), WSOL.toBuffer()], DBC_PROGRAM,
)[0]; // devnet 实测：DBC 建池永远是 (base, quote)，不按大小排序
if (await conn.getAccountInfo(pool)) console.log('4 createPool SKIP exists', pool.toBase58());
else {
  if (!MOTHER_URI) throw new Error('MOTHER_URI 必填（Token-2022 uri 上链后不可改）');
  const tx = await dbc.creator.createPool({
    name: MOTHER_NAME, symbol: MOTHER_SYMBOL, uri: MOTHER_URI,
    payer: payer.publicKey, poolCreator: payer.publicKey,
    config: MOTHER_TABLE, baseMint: mintKp.publicKey,
  });
  await provider.sendAndConfirm(tx, [mintKp]);
  console.log('4 createPool OK', pool.toBase58());
}

// 5 transferPoolCreator → config PDA（曲线费只认 creator 签名）
const ps = (await dbc.state.getPool(pool)).poolState;
if (ps.creator.equals(CONFIG)) console.log('5 transferPoolCreator SKIP already config');
else {
  await provider.sendAndConfirm(await dbc.creator.transferPoolCreator({
    pool, creator: payer.publicKey, newCreator: CONFIG,
  }), []);
  console.log('5 transferPoolCreator OK');
}

// 6 create_mother_mint：只认池，顺手建 dev_vault 的 ATA（5% 的落脚点）
if (await exists(tokenConfig(mintKp.publicKey))) console.log('6 create_mother_mint SKIP exists');
else {
  await provider.sendAndConfirm(await fair.methods.createMotherMint({
    name: fixed(MOTHER_NAME, 32), symbol: fixed(MOTHER_SYMBOL, 10), uri: fixed(MOTHER_URI, 200),
  }).accounts({
    admin: payer.publicKey, config: CONFIG, motherMint: mintKp.publicKey,
    allowedCurve, dbcProgram: DBC_PROGRAM, dbcConfig: MOTHER_TABLE, dbcPool: pool,
    devVault: DEV_VAULT,
    devVaultAta: (await import('@solana/spl-token')).getAssociatedTokenAddressSync(mintKp.publicKey, DEV_VAULT, true, TOKEN_2022_PROGRAM_ID),
    tokenConfig: tokenConfig(mintKp.publicKey), launchReceipt: receipt(mintKp.publicKey),
    tokenProgram: TOKEN_2022_PROGRAM_ID,
    associatedTokenProgram: (await import('@solana/spl-token')).ASSOCIATED_TOKEN_PROGRAM_ID,
    systemProgram: SystemProgram.programId,
  }).transaction(), []);
  console.log('6 create_mother_mint OK');
}

const cfgNow = await fair.account.config.fetch(CONFIG);
console.log('DONE motherMint =', cfgNow.motherMint.toBase58(), '| token_count =', cfgNow.tokenCount.toString());
fs.writeFileSync(path.join(KEY_DIR, 'bootstrap-v1.json'), JSON.stringify({
  program: fairId.toBase58(), config: CONFIG.toBase58(), motherTable: MOTHER_TABLE.toBase58(),
  motherMint: mintKp.publicKey.toBase58(), motherPool: pool.toBase58(), devVault: DEV_VAULT.toBase58(),
}, null, 2));
