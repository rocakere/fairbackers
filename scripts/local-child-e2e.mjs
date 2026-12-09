// 子币本地端到端（可续跑）：
// 建池（子表）→ creator 转给 token_config PDA → create_child_token
// → 曲线买满门槛 → 迁移 DAMM v2 → 领曲线费 → split_child_fees 85/10/5
import fs from 'fs';
import path from 'path';
import os from 'os';
import BN from 'bn.js';
import * as anchorPkg from '@coral-xyz/anchor';
import {
  Connection, Keypair, PublicKey, SystemProgram, Transaction,
} from '@solana/web3.js';
import {
  getAssociatedTokenAddressSync, TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID,
} from '@solana/spl-token';
import { DynamicBondingCurveClient, SwapMode } from '@meteora-ag/dynamic-bonding-curve-sdk';

const anchor = anchorPkg.default ?? anchorPkg;

const RPC = process.env.RPC || 'http://127.0.0.1:8899';
const PAYER_KEY = process.env.PAYER_KEY || '';
const KEY_DIR = process.env.FAIR_KEYS_DIR || path.join(os.homedir(), '.fair-keys-v1-local');
if (!PAYER_KEY) throw new Error('missing PAYER_KEY');
if (!process.env.DAMM_CONFIG) throw new Error('missing DAMM_CONFIG');
const DAMM_CONFIG = new PublicKey(process.env.DAMM_CONFIG);
const CHILD_TABLE = new PublicKey(process.env.DBC_CHILD_CONFIG || '4zqFW9ABrV8M4QdgdpKXythdmZcXVLSeBio4Z8cDzWoL');

const DBC_PROGRAM = new PublicKey('dbcij3LWUppWqq96dh6gJWwBifmcGfLSB5D4DuSMaqN');
const WSOL = new PublicKey('So11111111111111111111111111111111111111112');

const conn = new Connection(RPC, 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(PAYER_KEY, 'utf8'))));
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
    await new Promise((r) => setTimeout(r, 1000));
  }
  throw new Error('unconfirmed ' + sig);
};
const fair = new anchor.Program(idl, provider);
const dbc = new DynamicBondingCurveClient(conn, 'confirmed');

const pda = (seeds, prog = fairId) => PublicKey.findProgramAddressSync(seeds, prog)[0];
const P = {
  config: pda([Buffer.from('config')]),
  burnVault: pda([Buffer.from('burn_vault')]),
  liqVault: pda([Buffer.from('liq_vault')]),
};
const tokenConfig = (mint) => pda([Buffer.from('token_config'), mint.toBuffer()]);
const receipt = (mint) => pda([Buffer.from('launch_receipt'), mint.toBuffer()]);
const allowedCurve = (prog, cfg) => pda([Buffer.from('allowed_curve'), prog.toBuffer(), cfg.toBuffer()]);
const dbcAuthority = (s) => pda([Buffer.from(s)], DBC_PROGRAM);
const dbcVault = (mint, pool) => pda([Buffer.from('token_vault'), mint.toBuffer(), pool.toBuffer()], DBC_PROGRAM);

let fails = 0;
const ok = (n, c, extra = '') => { console.log(`${c ? 'PASS' : 'FAIL'}  ${n}${extra ? ' ' + extra : ''}`); if (!c) fails++; };
const info = (n, extra = '') => console.log(`SKIP  ${n}${extra ? ' ' + extra : ''}`);
const sol = (l) => (Number(l) / 1e9).toFixed(6);
const bal = async (pk) => Number(await conn.getBalance(pk));
const fixed = (s, n) => { const o = new Array(n).fill(0); for (let i = 0; i < Math.min(s.length, n); i++) o[i] = s.charCodeAt(i); return o; };
const exists = async (pk) => !!(await conn.getAccountInfo(pk));

function loadOrGen(name) {
  const f = path.join(KEY_DIR, name);
  if (fs.existsSync(f)) return Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(f, 'utf8'))));
  const kp = Keypair.generate();
  fs.writeFileSync(f, JSON.stringify(Array.from(kp.secretKey)));
  return kp;
}

// 出口模式：0 = creator 本人，1 = 母币加池金库，2 = creator 指定的程序账户。
const EXIT_MODE = Number(process.env.EXIT_MODE ?? '0');
const exitModeArg = EXIT_MODE === 2 ? { external: {} }
  : EXIT_MODE === 1 ? { motherLiquidity: {} } : { creator: {} };
// 外部出口的落点：必须是「程序持有、已付租金」的账户。本地用 config PDA（owner = 本程序）。
const EXIT_DEST = P.config;

// 同一个脚本可以被复用来起多枚子币：CHILD_SLOT 只决定用哪个本地密钥文件，
// 其余（token_config / 曲线池 / DAMM position）全部按 mint 现场派生，互不影响。
// 多币独立性验证（2026-12-09）就是用 CHILD_SLOT=0 / 1 各起一枚。
const SLOT = process.env.CHILD_SLOT ?? String(EXIT_MODE);
const childKp = loadOrGen(`v1-child-mint-${SLOT}.json`);
const CHILD = childKp.publicKey;
const TC = tokenConfig(CHILD);
const POOL = PublicKey.findProgramAddressSync(
  [Buffer.from('pool'), CHILD_TABLE.toBuffer(), CHILD.toBuffer(), WSOL.toBuffer()], DBC_PROGRAM,
)[0];
const AC = allowedCurve(DBC_PROGRAM, CHILD_TABLE);

console.log(`=== 子币本地端到端（85 / 10 / 5）ExitMode=${EXIT_MODE} ===`);
console.log('  mint  ', CHILD.toBase58());
console.log('  table ', CHILD_TABLE.toBase58());
console.log('  pool  ', POOL.toBase58());
console.log('  tc    ', TC.toBase58());

// ── [1] allow_curve（子表）──────────────────────────────────────────────────
console.log('\n[1] 子表登记 allow_curve');
if (await exists(AC)) info('已登记');
else {
  const sortDesc = CHILD.toBuffer().compare(WSOL.toBuffer()) > 0;
  await provider.sendAndConfirm(await fair.methods.allowCurve({
    poolSeed: fixed('pool', 8), poolSeedLen: 4, sortDesc,
    poolConfigOff: 72, poolCreatorOff: 104, poolBaseMintOff: 136,
    poolBaseReserveOff: 232, poolQuoteReserveOff: 240,
    cfgLeftoverOff: 72, cfgThresholdOff: 264, cfgSupplyOff: 344,
    // cliff_fee_numerator 在配置表里的偏移（2026-12-09 按原始 data 逐字节定位）。
    cfgFeeOff: 104,
  }).accounts({
    admin: payer.publicKey, config: P.config, dbcProgram: DBC_PROGRAM, dbcConfig: CHILD_TABLE,
    allowedCurve: AC, systemProgram: SystemProgram.programId,
  }).transaction(), []);
}
ok('子表已登记', await exists(AC));

// ── [2] createPool（子表）───────────────────────────────────────────────────
console.log('\n[2] createPool（子币 10 亿枚一次性铸满）');
const thr = 400_000_000_000n; // 子表同样 400 SOL 毕业
console.log('  毕业门槛', sol(thr.toString()), 'SOL');
if (await exists(POOL)) info('池已存在', POOL.toBase58());
else {
  await provider.sendAndConfirm(await dbc.creator.createPool({
    name: 'CHILD', symbol: 'CHILD', uri: 'https://fair.local/child.json',
    payer: payer.publicKey, poolCreator: payer.publicKey,
    config: CHILD_TABLE, baseMint: CHILD,
  }), [childKp]);
}
let ps = (await dbc.state.getPool(POOL)).poolState;
ok('曲线池已建', ps.baseMint.equals(CHILD), POOL.toBase58());

// ── [3] creator 转给 token_config PDA ───────────────────────────────────────
console.log('\n[3] transferPoolCreator → token_config PDA');
if (ps.creator.equals(TC)) info('creator 已是 token_config');
else {
  await provider.sendAndConfirm(await dbc.creator.transferPoolCreator({
    pool: POOL, creator: payer.publicKey, newCreator: TC,
  }), []);
  ps = (await dbc.state.getPool(POOL)).poolState;
}
ok('池 creator = token_config', ps.creator.equals(TC), ps.creator.toBase58());

// ── [4] create_child_token ─────────────────────────────────────────────────
console.log(`\n[4] create_child_token（ExitMode=${EXIT_MODE}）`);
if (await exists(TC)) info('token_config 已存在');
else {
  await provider.sendAndConfirm(await fair.methods.createChildToken(
    { name: fixed('CHILD', 32), symbol: fixed('CHILD', 10), uri: fixed('https://fair.local/child.json', 200) },
    exitModeArg,
    EXIT_MODE === 2 ? EXIT_DEST : PublicKey.default,
    new Array(32).fill(0),
  ).accounts({
    creator: payer.publicKey, config: P.config, childMint: CHILD,
    allowedCurve: AC, dbcProgram: DBC_PROGRAM, dbcConfig: CHILD_TABLE, dbcPool: POOL,
    tokenConfig: TC, launchReceipt: receipt(CHILD),
    tokenProgram: TOKEN_2022_PROGRAM_ID, systemProgram: SystemProgram.programId,
  }).remainingAccounts(
    EXIT_MODE === 2 ? [{ pubkey: EXIT_DEST, isSigner: false, isWritable: false }] : [],
  ).transaction(), [childKp]);
}
const tcAcc = await fair.account.tokenConfig.fetch(TC);
ok('token_config 已登记', tcAcc.mint.equals(CHILD));
if (EXIT_MODE === 0) {
  ok('85% 出口 = 创建者本人', tcAcc.creator.equals(payer.publicKey), tcAcc.creator.toBase58());
  ok('exit_mode = Creator(0)', Number(tcAcc.exitMode) === 0 || tcAcc.exitMode.hasOwnProperty('creator'));
} else if (EXIT_MODE === 1) {
  ok('exit_mode = MotherLiquidity(1)', Number(tcAcc.exitMode) === 1 || tcAcc.exitMode.hasOwnProperty('motherLiquidity'));
} else {
  ok('exit_mode = External(2)', Number(tcAcc.exitMode) === 2 || tcAcc.exitMode.hasOwnProperty('external'));
  ok('外部出口地址已登记', tcAcc.exitProgram.equals(EXIT_DEST), tcAcc.exitProgram.toBase58());
}

// ── [5] 曲线买满门槛 ────────────────────────────────────────────────────────
console.log('\n[5] 曲线买满门槛');
ps = (await dbc.state.getPool(POOL)).poolState;
const prog = Number(ps.migrationProgress.toString());
if (prog > 0) info('已毕业', `progress=${prog} quote=${sol(ps.quoteReserve.toString())}`);
else {
  let round = 0;
  while (round < 60) {
    round++;
    const st = (await dbc.state.getPool(POOL)).poolState;
    if (Number(st.migrationProgress.toString()) >= 2) break;
    const q = BigInt(st.quoteReserve.toString());
    const room = thr - q;
    const amt = room > 5_000_000_000n ? 50_000_000_000n : (room * 105n / 100n > 200_000_000n ? room * 105n / 100n : 500_000_000n);
    try {
      await provider.sendAndConfirm(await dbc.pool.swap2({
        owner: payer.publicKey, payer: payer.publicKey, pool: POOL,
        swapBaseForQuote: false, referralTokenAccount: null,
        swapMode: SwapMode.PartialFill, amountIn: new BN(amt.toString()), minimumAmountOut: new BN(0),
      }), []);
    } catch (e) {
      console.log('  买入停止:', String(e.message).split('\n')[0].slice(0, 90));
      break;
    }
    const now = (await dbc.state.getPool(POOL)).poolState;
    console.log(`  第 ${round} 笔 → quote ${sol(now.quoteReserve.toString())} progress=${now.migrationProgress}`);
    if (Number(now.migrationProgress.toString()) >= 2) break;
  }
}
ps = (await dbc.state.getPool(POOL)).poolState;
ok('曲线已毕业', Number(ps.migrationProgress.toString()) > 0,
  `quote=${sol(ps.quoteReserve.toString())} progress=${ps.migrationProgress}`);

// ── [6] 迁移 DAMM v2 ───────────────────────────────────────────────────────
console.log('\n[6] 迁移 DAMM v2');
if (Number(ps.isMigrated.toString()) === 1) info('已迁移');
else {
  const res = await dbc.migration.migrateToDammV2({ payer: payer.publicKey, pool: POOL, dammConfig: DAMM_CONFIG });
  const extra = [res.firstPositionNftKeypair, res.secondPositionNftKeypair].filter(Boolean);
  await provider.sendAndConfirm(res.transaction, extra);
  ps = (await dbc.state.getPool(POOL)).poolState;
}
ok('子币池已迁移', Number(ps.isMigrated.toString()) === 1);

// ── [7] 领曲线费（85% 的源头）──────────────────────────────────────────────
console.log('\n[7] 领曲线费（进 token_config，等 keeper 分账）');
ps = (await dbc.state.getPool(POOL)).poolState;
const pending = BigInt(ps.creatorQuoteFee.toString());
const beforeTc = await bal(TC);
const beforePayer = await bal(payer.publicKey);
// 子币池 creator 是这枚币自己的 token_config，因此 creator 侧 ATA 按 TC 派生（母币才是 config）。
const baseAta = getAssociatedTokenAddressSync(CHILD, TC, true, TOKEN_2022_PROGRAM_ID);
const wsolAta = getAssociatedTokenAddressSync(WSOL, TC, true, TOKEN_PROGRAM_ID);
const baseAtaPre = await provider.connection.getAccountInfo(baseAta);
if (pending === 0n) info('无应计曲线费');
else {
  await provider.sendAndConfirm(await fair.methods.claimCurveFees().accounts({
    payer: payer.publicKey, config: P.config, tokenConfig: TC, mint: CHILD,
    allowedCurve: AC, dbcProgram: DBC_PROGRAM, dbcConfig: CHILD_TABLE, dbcPool: POOL,
    dbcPoolAuthority: dbcAuthority('pool_authority'), dbcEventAuthority: dbcAuthority('__event_authority'),
    baseVault: dbcVault(CHILD, POOL), quoteVault: dbcVault(WSOL, POOL),
    creatorBaseAta: baseAta, creatorWsolAta: wsolAta, wsolMint: WSOL,
    tokenProgram: TOKEN_2022_PROGRAM_ID, quoteTokenProgram: TOKEN_PROGRAM_ID,
    associatedTokenProgram: new PublicKey('ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL'),
    systemProgram: SystemProgram.programId,
  }).transaction(), []);
}
const afterTc = await bal(TC);
const afterPayer = await bal(payer.publicKey);
if (pending > 0n) ok('曲线费已进 token_config', afterTc > beforeTc, `+${sol(afterTc - beforeTc)} SOL`);
else info('本次无可领曲线费（已在上一次领完）');
// 押金口径：临时 WSOL ATA 的押金必须原额退回（合约内 move_lamports 还 payer）。
// 唯一会长期留在链上的支出是「首次建 base ATA」的租金 —— base ATA 长期复用、只建一次，
// 之后每次领费都不再花。这里把首建租金单独算出来，断言其余只有交易费。
const baseAtaPost = await provider.connection.getAccountInfo(baseAta);
const baseAtaLen = baseAtaPost ? baseAtaPost.data.length : 165;
const baseAtaRent = baseAtaPre ? 0 : await provider.connection.getMinimumBalanceForRentExemption(baseAtaLen);
const spend = beforePayer - afterPayer;
ok('押金不再由调用方垫', spend <= baseAtaRent + 50_000,
  `payer 净出 ${sol(spend)} = 首次 base ATA 租金 ${sol(baseAtaRent)} + 交易费（临时 WSOL 押金已原额退回）`);

// ── [8] split_child_fees 85 / 10 / 5 ──────────────────────────────────────
console.log(`\n[8] 子币分账 85 / 10 / 5（出口 ${EXIT_MODE}）`);
const destPk = EXIT_MODE === 0 ? payer.publicKey : EXIT_MODE === 1 ? P.liqVault : EXIT_DEST;
const s0 = { burn: await bal(P.burnVault), liq: await bal(P.liqVault), creator: await bal(payer.publicKey), dest: await bal(destPk) };
// tc 的租金门槛按它自己的账户尺寸算（合约里也是这么判的），不要写死 0.001 SOL。
const TC_RENT = await provider.connection.getMinimumBalanceForRentExemption(
  (await provider.connection.getAccountInfo(TC)).data.length);
const src = (await bal(TC)) - TC_RENT;
if (src <= 0) info('token_config 无可分余额');
else {
  await provider.sendAndConfirm(await fair.methods.splitChildFees().accounts({
    config: P.config, tokenConfig: TC, burnVault: P.burnVault, liqVault: P.liqVault,
    creatorDest: destPk, exitProgram: EXIT_MODE === 2 ? EXIT_DEST : null,
  }).transaction(), []);
}
const s1 = { burn: await bal(P.burnVault), liq: await bal(P.liqVault), creator: await bal(payer.publicKey), dest: await bal(destPk) };
const d = { burn: s1.burn - s0.burn, liq: s1.liq - s0.liq, creator: s1.creator - s0.creator, dest: s1.dest - s0.dest };
console.log(`  分账源 ${sol(src)} → 出口 ${sol(d.dest)} / burn ${sol(d.burn)} / liq ${sol(d.liq)}`);
// 已经分过账时 src 只剩租金，此时没有可断言的增量，明确 SKIP 而不是记 FAIL。
if (src > 0) {
  if (EXIT_MODE === 1) {
    // 出口与加池金库是同一个账户，两腿合并记一笔 90%。
    ok('85% + 5% 合计归加池金库', Math.abs(d.liq / src - 0.90) < 0.01, `${(d.liq / src * 100).toFixed(2)}%`);
  } else {
    const label = EXIT_MODE === 0 ? '创建者' : '外部出口账户';
    ok(`85% 归${label}`, Math.abs(d.dest / src - 0.85) < 0.01, `${(d.dest / src * 100).toFixed(2)}%`);
    ok('5% 进加池金库', Math.abs(d.liq / src - 0.05) < 0.01, `${(d.liq / src * 100).toFixed(2)}%`);
  }
  ok('10% 进销毁金库', Math.abs(d.burn / src - 0.10) < 0.01, `${(d.burn / src * 100).toFixed(2)}%`);
} else info('已无待分账余额（上一次已按 85/10/5 分完）');

console.log('\n=== 结果 ===');
console.log(`  子币 mint ${CHILD.toBase58()}`);
console.log(`  曲线池    ${POOL.toBase58()}`);
console.log(`  失败断言  ${fails}`);
process.exit(fails ? 1 : 0);
