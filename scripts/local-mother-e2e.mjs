// 母币本地端到端（可续跑）：基线 → 曲线买满 400 SOL → 领曲线费(80%) → 4321 分账
// → 迁移 DAMM v2 → 提 5% leftover(=5000万) → position 归属校验 + bind_pool（起跑释放时钟）
// → 迁移后池费(80%) → 再分账 → 5% 归属释放（local-fast-vest：60s 悬崖 + 每分钟 1/10）
//
// 每一步都先读链上状态，做过就跳过，可反复执行。
import fs from 'fs';
import path from 'path';
import os from 'os';
import BN from 'bn.js';
import * as anchorPkg from '@coral-xyz/anchor';
import {
  Connection, Keypair, PublicKey, SystemProgram, Transaction,
} from '@solana/web3.js';
import {
  getAssociatedTokenAddressSync, createAssociatedTokenAccountIdempotentInstruction,
  TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID, ASSOCIATED_TOKEN_PROGRAM_ID,
} from '@solana/spl-token';
import { DynamicBondingCurveClient, SwapMode } from '@meteora-ag/dynamic-bonding-curve-sdk';
import cpAmmPkg from '@meteora-ag/cp-amm-sdk';

const anchor = anchorPkg.default ?? anchorPkg;
const { CpAmm, cpAmmCoder, derivePoolAuthority } = cpAmmPkg;

const RPC = process.env.RPC || 'http://127.0.0.1:8899';
const PAYER_KEY = process.env.PAYER_KEY || '';
const KEY_DIR = process.env.FAIR_KEYS_DIR || path.join(os.homedir(), '.fair-keys-v1-local');
const CONFIRM = Number(process.env.CONFIRM || 0);
if (!PAYER_KEY) throw new Error('missing PAYER_KEY');
if (!process.env.DAMM_CONFIG) throw new Error('missing DAMM_CONFIG');
const DAMM_CONFIG = new PublicKey(process.env.DAMM_CONFIG);

const DBC_PROGRAM = new PublicKey('dbcij3LWUppWqq96dh6gJWwBifmcGfLSB5D4DuSMaqN');
const DAMM_PROGRAM = new PublicKey('cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const WSOL = new PublicKey('So11111111111111111111111111111111111111112');
const ATA_PROGRAM = new PublicKey('ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL');
const DEFAULT = '11111111111111111111111111111111';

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
const amm = new CpAmm(conn);

const pda = (seeds, prog = fairId) => PublicKey.findProgramAddressSync(seeds, prog)[0];
const P = {
  config: pda([Buffer.from('config')]),
  burnVault: pda([Buffer.from('burn_vault')]),
  dividendVault: pda([Buffer.from('dividend_vault')]),
  liqVault: pda([Buffer.from('liq_vault')]),
  opsVault: pda([Buffer.from('ops_vault')]),
  devVault: pda([Buffer.from('dev_vault')]),
};
const tokenConfig = (mint) => pda([Buffer.from('token_config'), mint.toBuffer()]);
const allowedCurve = (prog, cfg) => pda([Buffer.from('allowed_curve'), prog.toBuffer(), cfg.toBuffer()]);
const allowedDamm = (prog) => pda([Buffer.from('allowed_damm'), prog.toBuffer()]);
const dbcAuthority = (s) => pda([Buffer.from(s)], DBC_PROGRAM);
const dbcVault = (mint, pool) => pda([Buffer.from('token_vault'), mint.toBuffer(), pool.toBuffer()], DBC_PROGRAM);
const dammPoolAuthority = derivePoolAuthority();
const cpEventAuthority = pda([Buffer.from('__event_authority')], DAMM_PROGRAM);

const boot = JSON.parse(fs.readFileSync(path.join(KEY_DIR, 'bootstrap-v1.json'), 'utf8'));
const MOTHER = new PublicKey(boot.motherMint);
const POOL = new PublicKey(boot.motherPool);
const TC = tokenConfig(MOTHER);
const TABLE = new PublicKey(process.env.DBC_MOTHER_CONFIG || boot.motherTable);
const THR = 400_000_000_000n;      // 400 SOL 毕业门槛
const DEV_RESERVE = 50_000_000n;   // 5% = 5000 万枚（6 位小数）

let fails = 0;
const ok = (name, cond, extra = '') => {
  console.log(`${cond ? 'PASS' : 'FAIL'}  ${name}${extra ? ' ' + extra : ''}`);
  if (!cond) fails++;
};
const info = (name, extra = '') => console.log(`SKIP  ${name}${extra ? ' ' + extra : ''}`);
const sol = (l) => (Number(l) / 1e9).toFixed(6);
const bal = async (pk) => Number(await conn.getBalance(pk));

async function ensureAta(owner, mint, prog) {
  const ata = getAssociatedTokenAddressSync(mint, owner, true, prog);
  if (!(await conn.getAccountInfo(ata))) {
    await provider.sendAndConfirm(new Transaction().add(
      createAssociatedTokenAccountIdempotentInstruction(payer.publicKey, ata, owner, mint, prog)), []);
  }
  return ata;
}
async function findDammPool() {
  if (process.env.DAMM_POOL) return new PublicKey(process.env.DAMM_POOL);
  for (const a of await conn.getProgramAccounts(DAMM_PROGRAM)) {
    try {
      const st = await amm.fetchPoolState(a.pubkey);
      if (st.tokenAMint.equals(MOTHER) || st.tokenBMint.equals(MOTHER)) return a.pubkey;
    } catch { /* 不是池账户 */ }
  }
  return null;
}
async function findPositions(dammPool) {
  const accs = await conn.getProgramAccounts(DAMM_PROGRAM, {
    filters: [{ memcmp: { offset: 8, bytes: dammPool.toBase58() } }],
  });
  const out = [];
  for (const a of accs) {
    try {
      const p = cpAmmCoder.accounts.decode('Position', a.account.data);
      if (!p.nft_mint || p.nft_mint.toBase58() === DEFAULT) continue;
      const perm = BigInt(p.permanent_locked_liquidity?.toString?.() ?? 0);
      const unl = BigInt(p.unlocked_liquidity?.toString?.() ?? 0);
      const vest = BigInt(p.vested_liquidity?.toString?.() ?? 0);
      out.push({ addr: a.pubkey, pos: p, perm, unl, vest, total: perm + unl + vest });
    } catch { /* skip */ }
  }
  return out.sort((a, b) => (a.total < b.total ? 1 : -1));
}
async function nftOwner(nftMint) {
  const largest = await conn.getTokenLargestAccounts(nftMint);
  const acc = largest.value.find((a) => Number(a.amount) > 0);
  if (!acc) return { ata: null, owner: null };
  const inf = await conn.getParsedAccountInfo(acc.address);
  return { ata: acc.address, owner: inf.value?.data?.parsed?.info?.owner ?? null };
}

console.log('=== 母币本地端到端 ===');
console.log('  program', fairId.toBase58());
console.log('  mint   ', MOTHER.toBase58());
console.log('  curve  ', POOL.toBase58());
console.log('  tokenCfg', TC.toBase58());
if (!CONFIRM) { console.log('\nDRY-RUN：加 CONFIRM=1 才发交易'); process.exit(0); }

// ── [0] 基线 ────────────────────────────────────────────────────────────────
console.log('\n[0] 基线');
let ps = (await dbc.state.getPool(POOL)).poolState;
let tc = await fair.account.tokenConfig.fetch(TC);
let cfg = await fair.account.config.fetch(P.config);
ok('母币已登记为 mother', tc.mint.equals(MOTHER) && tc.isMother);
ok('池 creator = 协议 config PDA（80% 费只认它）', ps.creator.equals(P.config), ps.creator.toBase58());
ok('token_config.curve_pool 指向本池', tc.curvePool.equals(POOL));
ok('config.mother_mint 指向本币', cfg.motherMint.equals(MOTHER));

// ── [1] 曲线买满 400 SOL ────────────────────────────────────────────────────
console.log('\n[1] 曲线成交 → 400 SOL 门槛');
const rentTc = await conn.getMinimumBalanceForRentExemption((await conn.getAccountInfo(TC)).data.length);
if (Number(ps.migrationProgress.toString()) >= 2) {
  info('曲线已毕业', `quote=${sol(ps.quoteReserve.toString())} progress=${ps.migrationProgress}`);
} else {
  for (let i = 0; i < 60; i++) {
    ps = (await dbc.state.getPool(POOL)).poolState;
    if (Number(ps.migrationProgress.toString()) >= 2) break;
    const q = BigInt(ps.quoteReserve.toString());
    const room = THR - q;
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
  }
  ps = (await dbc.state.getPool(POOL)).poolState;
  ok('quote 储备达到 400 SOL', BigInt(ps.quoteReserve.toString()) >= THR, sol(ps.quoteReserve.toString()));
  ok('迁移进度 = LockedVesting(2)，可迁移', Number(ps.migrationProgress.toString()) >= 2, `progress=${ps.migrationProgress}`);
}

// ── [2] 领曲线费（80%）────────────────────────────────────────────────────────
console.log('\n[2] 领曲线费（曲线 1.5% 费率的 80%）');
ps = (await dbc.state.getPool(POOL)).poolState;
const pending = BigInt(ps.creatorQuoteFee.toString());
if (pending === 0n) {
  info('曲线费已领过（应计为 0）');
} else {
  console.log('  应计 creatorQuoteFee =', sol(pending.toString()), 'SOL');
  const before = await bal(TC);
  const baseAta = await ensureAta(P.config, MOTHER, TOKEN_2022_PROGRAM_ID);
  const wsolAta = getAssociatedTokenAddressSync(WSOL, P.config, true, TOKEN_PROGRAM_ID);
  await provider.sendAndConfirm(await fair.methods.claimCurveFees().accounts({
    payer: payer.publicKey, config: P.config, tokenConfig: TC, mint: MOTHER,
    allowedCurve: allowedCurve(DBC_PROGRAM, TABLE), dbcProgram: DBC_PROGRAM, dbcConfig: TABLE, dbcPool: POOL,
    dbcPoolAuthority: dbcAuthority('pool_authority'), dbcEventAuthority: dbcAuthority('__event_authority'),
    baseVault: dbcVault(MOTHER, POOL), quoteVault: dbcVault(WSOL, POOL),
    creatorBaseAta: baseAta, creatorWsolAta: wsolAta, wsolMint: WSOL,
    tokenProgram: TOKEN_2022_PROGRAM_ID, quoteTokenProgram: TOKEN_PROGRAM_ID,
    associatedTokenProgram: ATA_PROGRAM, systemProgram: SystemProgram.programId,
  }).transaction(), []);
  const after = await bal(TC);
  ok('曲线费已进 token_config', after > before, `+${sol(after - before)} SOL`);
  ok('净额 ≈ 应计毛额（差额仅 ATA 关账租金）',
    Math.abs((after - before) - Number(pending)) < 20_000_000, `应计 ${sol(Number(pending))}`);
}

// ── [3] 4321 分账 ───────────────────────────────────────────────────────────
console.log('\n[3] 分账 40/30/20/10');
const src = (await bal(TC)) - rentTc;
if (src <= 5_000_000) {
  info('token_config 无可分余额');
} else {
  const v0 = { burn: await bal(P.burnVault), div: await bal(P.dividendVault), liq: await bal(P.liqVault), ops: await bal(P.opsVault) };
  await provider.sendAndConfirm(await fair.methods.splitMotherFees().accounts({
    config: P.config, tokenConfig: TC,
    burnVault: P.burnVault, dividendVault: P.dividendVault, liqVault: P.liqVault, opsVault: P.opsVault,
  }).transaction(), []);
  const v1 = { burn: await bal(P.burnVault), div: await bal(P.dividendVault), liq: await bal(P.liqVault), ops: await bal(P.opsVault) };
  const d = { burn: v1.burn - v0.burn, div: v1.div - v0.div, liq: v1.liq - v0.liq, ops: v1.ops - v0.ops };
  console.log(`  分账源 ${sol(src)} → burn ${sol(d.burn)} / div ${sol(d.div)} / liq ${sol(d.liq)} / ops ${sol(d.ops)}`);
  const pct = (x) => x / src;
  ok('burn 40%', Math.abs(pct(d.burn) - 0.40) < 0.005, `${(pct(d.burn) * 100).toFixed(2)}%`);
  ok('dividend 30%', Math.abs(pct(d.div) - 0.30) < 0.005, `${(pct(d.div) * 100).toFixed(2)}%`);
  ok('liquidity 20%', Math.abs(pct(d.liq) - 0.20) < 0.005, `${(pct(d.liq) * 100).toFixed(2)}%`);
  ok('ops 10%', Math.abs(pct(d.ops) - 0.10) < 0.005, `${(pct(d.ops) * 100).toFixed(2)}%`);
}

// ── [4] 迁移 DAMM v2 ────────────────────────────────────────────────────────
console.log('\n[4] 迁移到 DAMM v2');
ps = (await dbc.state.getPool(POOL)).poolState;
if (Number(ps.isMigrated.toString()) === 1) {
  info('已迁移');
} else {
  const res = await dbc.migration.migrateToDammV2({ payer: payer.publicKey, pool: POOL, dammConfig: DAMM_CONFIG });
  const extra = [res.firstPositionNftKeypair, res.secondPositionNftKeypair].filter(Boolean);
  await provider.sendAndConfirm(res.transaction, extra);
  ps = (await dbc.state.getPool(POOL)).poolState;
}
ok('曲线池已迁移', Number(ps.isMigrated.toString()) === 1);
ok('迁移进度 = CreatedPool(3)', Number(ps.migrationProgress.toString()) === 3, `progress=${ps.migrationProgress}`);
const DAMM_POOL = await findDammPool();
ok('找到 DAMM 池', !!DAMM_POOL, DAMM_POOL?.toBase58());

// ── [5] 提 5% leftover（5000 万枚 → dev_vault）────────────────────────────────
console.log('\n[5] 提取 5% 预留（50,000,000 枚）');
const devAta = await ensureAta(P.devVault, MOTHER, TOKEN_2022_PROGRAM_ID);
const devBefore = BigInt((await conn.getTokenAccountBalance(devAta)).value.amount);
if (Number(ps.isWithdrawLeftover.toString()) === 1) {
  info('leftover 已提取', `dev_vault=${(Number(devBefore) / 1e6).toFixed(6)} 枚`);
} else {
  await provider.sendAndConfirm(await dbc.migration.withdrawLeftover({ payer: payer.publicKey, pool: POOL }), []);
  ps = (await dbc.state.getPool(POOL)).poolState;
}
const devAfter = BigInt((await conn.getTokenAccountBalance(devAta)).value.amount);
ok('leftover 标记已置位', Number(ps.isWithdrawLeftover.toString()) === 1);
const got5 = devAfter - devBefore;
if (got5 > 0n) {
  // DEV_RESERVE 是「枚」，链上余额是最小单位（6 位小数），比较前统一换算。
  const reserveUnits = BigInt(DEV_RESERVE) * 1_000_000n;
  ok('dev_vault 本次收到 5% = 50,000,000 枚',
    got5 >= reserveUnits && got5 <= reserveUnits + 1_000_000n,
    `+${got5} 最小单位（期望 ${reserveUnits}）`);
}
const devReleasedNow = BigInt((await fair.account.config.fetch(P.config)).devReleased.toString());
const devClosed = devAfter + devReleasedNow;
ok('5% 预留闭合：dev_vault 余额 + 已释放 = 50,000,000 枚',
  devClosed >= DEV_RESERVE * 1_000_000n && devClosed <= DEV_RESERVE * 1_000_000n + 100n,
  `余额 ${(Number(devAfter) / 1e6).toFixed(6)} + 已释放 ${(Number(devReleasedNow) / 1e6).toFixed(6)} = ${(Number(devClosed) / 1e6).toFixed(6)} 枚`);

// ── [6] position 归属 + bind_pool（起跑释放时钟）──────────────────────────────
console.log('\n[6] position 归属 + bind_pool');
const positions = await findPositions(DAMM_POOL);
ok('DAMM 池有 position', positions.length > 0, `共 ${positions.length} 个`);
const locked = positions.find((p) => p.perm > 0n) ?? positions[0];
const holder = await nftOwner(locked.pos.nft_mint);
ok('永久锁 position 的 NFT 由 config 持有', holder.owner === P.config.toBase58(), `owner=${holder.owner}`);

// 合约核对的是「NFT 在这张 data 里写着 mint / owner=config / amount=1 的代币账户里」，
// 不要求 ATA（DBC 建的那个账户 authority 是 config 这个 PDA，链下签不动、根本转不进 ATA）。
// 所以这里不做转账，直接把 holder 账户当 remaining[0] 传进去。

tc = await fair.account.tokenConfig.fetch(TC);
if (!tc.pool.equals(PublicKey.default)) {
  info('token_config 已 bind', tc.pool.toBase58());
} else {
  const st = await amm.fetchPoolState(DAMM_POOL);
  const aIsMint = st.tokenAMint.equals(MOTHER);
  await provider.sendAndConfirm(await fair.methods.bindPool().accounts({
    config: P.config, tokenConfig: TC, mint: MOTHER,
    allowedDamm: allowedDamm(DAMM_PROGRAM), dammProgram: DAMM_PROGRAM,
    pool: DAMM_POOL, position: locked.addr, positionNft: locked.pos.nft_mint,
    vaultA: st.tokenAVault, vaultB: st.tokenBVault,
    tokenAProgram: aIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
    tokenBProgram: aIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
  }).remainingAccounts([
    {
      // 这枚 NFT 的持币账户：data 里 mint / owner=config / amount=1 三项链上逐一核对。
      pubkey: new PublicKey(holder.ata),
      isSigner: false, isWritable: false,
    },
    {
      // DBC 曲线池：链上用它的 owner 现场推导 DBC pool_authority，再校验 DAMM 池 creator。
      pubkey: tc.curvePool,
      isSigner: false, isWritable: false,
    },
  ]).transaction(), []);
  tc = await fair.account.tokenConfig.fetch(TC);
}
ok('token_config.pool 已绑定 DAMM 池', tc.pool.equals(DAMM_POOL));
ok('token_config.position 指向永久锁 position', tc.position.equals(locked.addr), tc.position.toBase58());
cfg = await fair.account.config.fetch(P.config);
ok('释放时钟已起跑（mother_created_at > 0）', Number(cfg.motherCreatedAt.toString()) > 0, cfg.motherCreatedAt.toString());

// ── [7] 迁移后池费（80%）+ 再分账 ─────────────────────────────────────────────
console.log('\n[7] 迁移后 DAMM 0.5% 池费（80%）');
let st = await amm.fetchPoolState(DAMM_POOL);
const progA = Number(st.tokenAFlag) === 1 ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID;
const progB = Number(st.tokenBFlag) === 1 ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID;
const adminWsol = await ensureAta(payer.publicKey, WSOL, TOKEN_PROGRAM_ID);
const adminFair = await ensureAta(payer.publicKey, MOTHER, progA);
const need = 30_000_000_000n;
const curW = BigInt((await conn.getTokenAccountBalance(adminWsol)).value.amount);
if (curW < need) {
  await provider.sendAndConfirm(new Transaction().add(SystemProgram.transfer({
    fromPubkey: payer.publicKey, toPubkey: adminWsol, lamports: Number(need - curW),
  })), []);
}
const swapIn = async (inMint, amt) => {
  const s = await amm.fetchPoolState(DAMM_POOL);
  const a = s.tokenAMint.equals(inMint);
  await provider.sendAndConfirm(await amm.swap({
    payer: payer.publicKey, pool: DAMM_POOL, inputTokenMint: inMint,
    outputTokenMint: a ? s.tokenBMint : s.tokenAMint,
    amountIn: new BN(amt.toString()), minimumAmountOut: new BN(0),
    tokenAMint: s.tokenAMint, tokenBMint: s.tokenBMint,
    tokenAVault: s.tokenAVault, tokenBVault: s.tokenBVault,
    tokenAProgram: progA, tokenBProgram: progB,
    referralTokenAccount: null,
  }), []);
};
let curPos = (await findPositions(DAMM_POOL)).find((p) => p.addr.equals(locked.addr));
const feeOf = (p) => BigInt((st.tokenAMint.equals(WSOL) ? p.pos.fee_a_pending : p.pos.fee_b_pending).toString());
if (feeOf(curPos) === 0n) {
  for (let i = 0; i < 4; i++) await swapIn(WSOL, 3_000_000_000n);
  const fairBal = BigInt((await conn.getTokenAccountBalance(adminFair)).value.amount);
  if (fairBal > 1_000_000n) await swapIn(MOTHER, (fairBal / 3n).toString());
}
st = await amm.fetchPoolState(DAMM_POOL);
curPos = (await findPositions(DAMM_POOL)).find((p) => p.addr.equals(locked.addr));
const pendWsol = feeOf(curPos);
console.log(`  position 缓存 pending = ${sol(pendWsol)}（DAMM 只在结算时回写，0 不代表无费）`);

const beforePool = await bal(TC);
const pairAta = await ensureAta(P.config, MOTHER, TOKEN_2022_PROGRAM_ID);
// 池费的 WSOL 通道是「这枚币自己的 ATA」（owner = token_config），不预建：
// 合约用 token_config 的租金建出来，领完立刻关账把费 + 租金一起退回 token_config。
const tcWsol = getAssociatedTokenAddressSync(WSOL, TC, true, TOKEN_PROGRAM_ID);
const aIsMint2 = st.tokenAMint.equals(MOTHER);
const nftAcc2 = new PublicKey(holder.ata);
await provider.sendAndConfirm(await fair.methods.claimPoolFee().accounts({
  config: P.config, tokenConfig: TC, fairMint: MOTHER, wsolMint: WSOL,
  wsolAta: tcWsol, pairAta,
  allowedDamm: allowedDamm(DAMM_PROGRAM), dammProgram: DAMM_PROGRAM,
  pool: DAMM_POOL, poolAuthority: dammPoolAuthority,
  tokenAVault: st.tokenAVault, tokenBVault: st.tokenBVault,
  position: locked.addr, positionNftAccount: nftAcc2,
  eventAuthority: cpEventAuthority,
  tokenAProgram: aIsMint2 ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
  tokenBProgram: aIsMint2 ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
  associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
  payer: payer.publicKey,
  systemProgram: SystemProgram.programId,
}).transaction(), []);
const afterPool = await bal(TC);
ok('池费已归集进 token_config', afterPool > beforePool, `+${sol(afterPool - beforePool)} SOL`);

console.log('\n[7b] 池费再分账 4321');
const s0 = { burn: await bal(P.burnVault), div: await bal(P.dividendVault), liq: await bal(P.liqVault), ops: await bal(P.opsVault) };
const src2 = (await bal(TC)) - rentTc;
await provider.sendAndConfirm(await fair.methods.splitMotherFees().accounts({
  config: P.config, tokenConfig: TC,
  burnVault: P.burnVault, dividendVault: P.dividendVault, liqVault: P.liqVault, opsVault: P.opsVault,
}).transaction(), []);
const s1 = { burn: await bal(P.burnVault), div: await bal(P.dividendVault), liq: await bal(P.liqVault), ops: await bal(P.opsVault) };
const d2 = { burn: s1.burn - s0.burn, div: s1.div - s0.div, liq: s1.liq - s0.liq, ops: s1.ops - s0.ops };
console.log(`  分账源 ${sol(src2)} → burn ${sol(d2.burn)} / div ${sol(d2.div)} / liq ${sol(d2.liq)} / ops ${sol(d2.ops)}`);
ok('池费 burn ≈40%', src2 > 0 && Math.abs(d2.burn / src2 - 0.4) < 0.01, `${(d2.burn / src2 * 100).toFixed(2)}%`);
ok('池费 dividend ≈30%', src2 > 0 && Math.abs(d2.div / src2 - 0.3) < 0.01, `${(d2.div / src2 * 100).toFixed(2)}%`);
ok('池费 liquidity ≈20%', src2 > 0 && Math.abs(d2.liq / src2 - 0.2) < 0.01, `${(d2.liq / src2 * 100).toFixed(2)}%`);
ok('池费 ops ≈10%', src2 > 0 && Math.abs(d2.ops / src2 - 0.1) < 0.01, `${(d2.ops / src2 * 100).toFixed(2)}%`);

// ── [8] 5% 归属释放 ─────────────────────────────────────────────────────────
console.log('\n[8] 5% 归属释放（本地加速：迁移后 60s 悬崖，之后每分钟 1/10）');
const devKp = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(path.join(KEY_DIR, 'dev.json'), 'utf8'))));
const benAta = await ensureAta(devKp.publicKey, MOTHER, TOKEN_2022_PROGRAM_ID);
const startAt = Number((await fair.account.config.fetch(P.config)).motherCreatedAt.toString());
const elapsed = () => Math.floor(Date.now() / 1000) - startAt;
const waitTo = async (sec) => {
  const d = sec - elapsed();
  if (d > 0) { console.log(`  等待 ${d}s…`); await new Promise((r) => setTimeout(r, d * 1000)); }
};
const harvest = async () => {
  const b0 = BigInt((await conn.getTokenAccountBalance(benAta)).value.amount);
  await provider.sendAndConfirm(await fair.methods.harvestDevVesting().accounts({
    config: P.config, motherMint: MOTHER, devVault: P.devVault, devVaultAta: devAta,
    beneficiaryAta: benAta, tokenProgram: TOKEN_2022_PROGRAM_ID,
  }).transaction(), []);
  const b1 = BigInt((await conn.getTokenAccountBalance(benAta)).value.amount);
  return { got: b1 - b0, total: b1 };
};
const totalDev = BigInt(DEV_RESERVE) * 1_000_000n;
// 本地快速档：60s 悬崖 + 每 60s 一期、共 10 期（生产为 180 天 + 每 30 天一期）。
// 阶梯，不是线性：期内任何时刻都停在上一个整期。
const vestedAt = (t) => {
  const e = Math.max(0, t - 60);
  const p = Math.min(Math.floor(e / 60), 10);
  return (totalDev * BigInt(p)) / 10n;
};
const near = (a, b, tol) => {
  const A = Number(a), B = Number(b);
  if (B === 0) return A === 0;
  return Math.abs(A - B) / B < tol;
};
let released = BigInt((await fair.account.config.fetch(P.config)).devReleased.toString());
if (released >= totalDev) {
  console.log(`SKIP  5% 已全部释放 ${(Number(released) / 1e6).toFixed(4)} 枚`);
  ok('累计 = 总量（全部释放）', released === totalDev, `${(Number(released) / 1e6).toFixed(4)} / ${DEV_RESERVE} 枚`);
} else {
  // 阶梯不是线性：cliff 结束后要再满一个 period（60s）才有第 1 期，
  // 所以起点等 t=120（悬崖 60 + 一期 60），不是 t=62。
  await waitTo(122);
  const r1 = await harvest();
  released += r1.got;
  const t1 = elapsed();
  ok('悬崖(60s)后首期释放 > 0', r1.got > 0n, `${(Number(r1.got) / 1e6).toFixed(4)} 枚`);
  ok('首期恰好 1/10（阶梯，不是按秒切）', near(r1.got, totalDev / 10n, 0.01),
    `实领 ${(Number(r1.got) / 1e6).toFixed(4)} / 期望 ${(Number(totalDev / 10n) / 1e6).toFixed(4)} 枚`);
  ok('首释累计 = 期数×总量/10（±2%）', near(released, vestedAt(t1), 0.02),
    `累计 ${(Number(released) / 1e6).toFixed(2)} / 期望 ${(Number(vestedAt(t1)) / 1e6).toFixed(2)} (t=${t1}s)`);

  // 每跨一期（60s）领一次，直到 10 期走完。
  const stepCheck = async (label) => {
    const e0 = elapsed();
    await new Promise((r) => setTimeout(r, 62000));
    if (released >= totalDev) { console.log(`  ${label} 已全部释放，跳过`); return; }
    const got = (await harvest()).got;
    released += got;
    const e1 = elapsed();
    const expGot = vestedAt(e1) - vestedAt(e0);
    ok(`${label} 本次 = 跨过的期数×总量/10（±5%）`, near(got, expGot, 0.05),
      `实领 ${(Number(got) / 1e6).toFixed(2)} / 期望 ${(Number(expGot) / 1e6).toFixed(2)} Δt=${e1 - e0}s`);
    ok(`${label} 累计 = vestedAt(t)（±2%）`, near(released, vestedAt(e1), 0.02),
      `累计 ${(Number(released) / 1e6).toFixed(2)} / 期望 ${(Number(vestedAt(e1)) / 1e6).toFixed(2)} (t=${e1}s)`);
  };
  // 逐期跑完第 2–9 期，每期一次领取，等于把「10 个月、每月 500 万」这条时间线完整走一遍。
  for (let i = 2; i <= 9; i++) await stepCheck(`第${i}期`);
  // 第 10 期（本地 60+600=660 秒）走完后剩余一次提完。
  if (released < totalDev) {
    await waitTo(668);
    const got = (await harvest()).got;
    released += got;
    const exp10 = totalDev / 10n;
    ok('第10期 恰好 1/10 且累计 = 全部 50,000,000', released === totalDev && near(got, exp10, 0.02),
      `本期 ${(Number(got) / 1e6).toFixed(4)} / 累计 ${(Number(released) / 1e6).toFixed(4)} 枚`);
  }
}
const r3 = { total: released };

console.log('\n=== 结果 ===');
console.log(`  曲线池   ${POOL.toBase58()}`);
console.log(`  DAMM 池  ${DAMM_POOL?.toBase58()}`);
console.log(`  position ${locked.addr.toBase58()}`);
console.log(`  dev 释放 ${(Number(r3.total) / 1e6).toFixed(4)} / ${DEV_RESERVE} 枚`);
console.log(`  失败断言 ${fails}`);
process.exit(fails ? 1 : 0);
