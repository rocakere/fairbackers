#!/usr/bin/env node
/**
 * 版本1（第六世界）keeper。
 *
 * 与版本0 `keeper/flp-keeper.mjs` 的关系：**调度骨架照搬，账户与指令全部重写**。
 * 照搬的部分（这几段是踩过坑才长出来的，不重造）：
 *   - 毕业 sweep：一次 `getPoolsByConfig` 拿全表，成本与池数脱钩；progress<2 但 quote 差最后一点时
 *     用 PartialFill 补一笔跨阈值（ExactIn 在 base 卖空后必 0x1791）—— v0 2026-12-07 devnet 实测。
 *   - 领费调度：6h 一批 / 7 天无成交判休眠降到 3 天 / 母 1 SOL、子 0.1 SOL 门槛 / 每批 8 个池。
 *   - 软错判定（NothingToSplit 等）不烧失败预算；连续 20 次硬失败才退出。
 *   - 租金地板开机实测（`getMinimumBalanceForRentExemption(0)`），查询失败时回购腿直接跳过。
 *   - 状态落盘 + 「重启不重复发」+ 启动自愈（dev_ata 空则重新武装 withdrawLeftover）。
 *
 * 重写的部分（版本1 的账户体系与 v0 不同，不能照抄）：
 *   - 曲线费：v0 是母子两条指令 + 钱进 sol_buffer；v1 是一条 `claim_curve_fees`，
 *     钱进**该币自己的 TokenConfig**，再由 `split_*_fees` 分账（谁的钱不会混）。
 *   - 池费：v1 的 `claim_pool_fee` 只认 config 作签名者，所以 position 的 NFT 必须由 config 持有；
 *     子币也一样（钱最后按 token_config 归属分账，但签名者是 config）。
 *   - 注册：v1 只认已建好的池，且要求 `pool.creator == token_config PDA`，所以先转账再注册。
 *
 * 网站侧说明：本 keeper 不刷新网站。网站 `/api/pools` 自己按「曲线配置表」扫链并缓存
 * （v0 的 `app/api/pools/route.ts` 就是这么做的，v1 沿用同一套思路），keeper 只管链上动作。
 *
 * 用法：
 *   RPC=https://api.devnet.solana.com PAYER_KEY=D:/flpwe3/flp-curve-lab/keys/admin.json \
 *   DAMM_CONFIG=A8gMrEPJkacWkcb3DGwtJwTe16HktSEfvwtuDh2MCtck node keeper/fair-keeper.mjs
 *   单腿试跑：SWEEP_ONCE=1 / HARVEST_ONCE=1 / REGISTER_ONCE=1
 */
import fs from 'fs';
import path from 'path';
import { fileURLToPath } from 'url';
import BN from 'bn.js';
import * as anchorPkg from '@coral-xyz/anchor';
import {
  Connection, Keypair, PublicKey, SystemProgram, Transaction,
} from '@solana/web3.js';
import {
  getAssociatedTokenAddressSync, createAssociatedTokenAccountInstruction,
  createAssociatedTokenAccountIdempotentInstruction,
  TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID, ASSOCIATED_TOKEN_PROGRAM_ID,
} from '@solana/spl-token';
import { DynamicBondingCurveClient, SwapMode } from '@meteora-ag/dynamic-bonding-curve-sdk';
import cpAmmPkg from '@meteora-ag/cp-amm-sdk';

const anchor = anchorPkg.default ?? anchorPkg;
const { CpAmm } = cpAmmPkg;

// ── 环境 ────────────────────────────────────────────────────────────────────
const RPC = process.env.RPC || process.env.SOLANA_RPC || '';
if (!RPC) throw new Error('missing env RPC');
const PAYER_KEY = process.env.PAYER_KEY || '';
if (!PAYER_KEY) throw new Error('missing env PAYER_KEY');
const HERE = path.dirname(fileURLToPath(import.meta.url));
const IDL_PATH = process.env.FAIR_IDL || path.join(HERE, '..', 'target', 'idl', 'fair_core.json');
// 迁移目标表必须显式给：devnet A8gMr… / mainnet 5ZgUWM42…。给默认值就是 v0 主网踩过的坑。
const DAMM_CONFIG_STR = process.env.DAMM_CONFIG || '';
if (!DAMM_CONFIG_STR) throw new Error('missing env DAMM_CONFIG (devnet A8gMr… / mainnet 5ZgUWM42…)');
const DBC_PROGRAM = new PublicKey(process.env.DBC_PROGRAM || 'dbcij3LWUppWqq96dh6gJWwBifmcGfLSB5D4DuSMaqN');
const DAMM_PROGRAM = new PublicKey(process.env.DAMM_PROGRAM || 'cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');

const POLL_MS = Number(process.env.POLL_MS || 30_000);
const GRAD_MS = Number(process.env.GRAD_MS || 60_000);
const HARVEST_MS = Number(process.env.HARVEST_MS || 6 * 3_600_000);
const DORMANT_AFTER_MS = Number(process.env.DORMANT_AFTER_MS || 7 * 86_400_000);
const DORMANT_MS = Number(process.env.DORMANT_MS || 3 * 86_400_000);
const MOTHER_MIN = Number(process.env.MOTHER_MIN_SOL || 1) * 1e9;
const CHILD_MIN = Number(process.env.CHILD_MIN_SOL || 0.1) * 1e9;
const HARVEST_BATCH = Number(process.env.HARVEST_BATCH || 8);
const SPLIT_MS = Number(process.env.SPLIT_MS || 600_000);
const BURN_MS = Number(process.env.BURN_MS || 900_000);
const ADD_LIQ_MS = Number(process.env.ADD_LIQ_MS || 3_600_000);
const VEST_MS = Number(process.env.VEST_MS || 86_400_000);
const OPS_MS = Number(process.env.OPS_MS || 3_600_000);
const ADD_LIQ_ON = Number(process.env.AUTO_ADD_LIQ ?? 1);
const BURN_ON = Number(process.env.AUTO_BURN ?? 1);
const MAX_FAIL = Number(process.env.MAX_FAIL || 20);
const REGISTER_ON = Number(process.env.AUTO_REGISTER ?? 1);
const TOL_BPS = 300n;

const WSOL = new PublicKey('So11111111111111111111111111111111111111112');
const DEFAULT = '11111111111111111111111111111111';
const DAMM_CONFIG = new PublicKey(DAMM_CONFIG_STR);

const conn = new Connection(RPC, 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(PAYER_KEY, 'utf8'))));
const dbc = new DynamicBondingCurveClient(conn, 'confirmed');
const amm = new CpAmm(conn);

const idl = JSON.parse(fs.readFileSync(IDL_PATH, 'utf8'));
const fairId = new PublicKey(idl.address);
const provider = new anchor.AnchorProvider(conn, new anchor.Wallet(payer), { commitment: 'confirmed' });
// 代理/公共 RPC 上 ws 订阅常被挡，anchor 的 .rpc() 会「交易已上链却超时」。统一走轮询确认。
provider.sendAndConfirm = async (tx, signers = []) => {
  if (!tx.recentBlockhash) tx.recentBlockhash = (await conn.getLatestBlockhash()).blockhash;
  tx.feePayer = payer.publicKey;
  tx.partialSign(payer, ...signers);
  const sig = await conn.sendRawTransaction(tx.serialize(), { skipPreflight: false, maxRetries: 5 });
  return confirmSig(conn, sig);
};
const fair = new anchor.Program(idl, provider);

async function confirmSig(conn, sig, tries = 90) {
  for (let i = 0; i < tries; i++) {
    const st = (await conn.getSignatureStatuses([sig])).value[0];
    if (st && (st.confirmationStatus === 'confirmed' || st.confirmationStatus === 'finalized')) {
      if (st.err) throw new Error(`tx failed: ${JSON.stringify(st.err)} (${sig})`);
      return sig;
    }
    await new Promise((r) => setTimeout(r, 1200));
  }
  throw new Error(`tx unconfirmed: ${sig}`);
}

// ── 日志 / 状态 ─────────────────────────────────────────────────────────────
const stateDir = process.env.KEEPER_STATE_DIR || path.join(HERE, '.keeper-state');
fs.mkdirSync(stateDir, { recursive: true });
const statePath = path.join(stateDir, 'v1-state.json');
const harvestPath = path.join(stateDir, 'v1-harvest.json');
const state = fs.existsSync(statePath) ? JSON.parse(fs.readFileSync(statePath, 'utf8')) : {};
const hstate = fs.existsSync(harvestPath) ? JSON.parse(fs.readFileSync(harvestPath, 'utf8')) : {};
// 状态文件一律「写临时文件 + rename」：进程在写一半时被杀掉，原来的 json 至少还是完整的，
// 下次启动不会因为半截文件整份解析失败、把进度清零。
const writeJson = (p, obj) => {
  const tmp = `${p}.tmp`;
  fs.writeFileSync(tmp, JSON.stringify(obj, null, 2));
  fs.renameSync(tmp, p);
};
const save = () => writeJson(statePath, state);
const saveH = () => writeJson(harvestPath, hstate);
const log = (...a) => console.log(new Date().toISOString(), ...a);
const rec = (k) => (state[k] ??= {});

let RENT_MIN = Number(process.env.RENT_MIN_LAMPORTS || 890_880);
let RENT_MIN_TRUSTED = !!process.env.RENT_MIN_LAMPORTS;
try {
  RENT_MIN = await conn.getMinimumBalanceForRentExemption(0);
  RENT_MIN_TRUSTED = true;
  log('[boot] rent floor 0B =', RENT_MIN, '(cluster)');
} catch (e) {
  log('[boot] rent floor query failed, fallback', RENT_MIN, '- burn/liquidity legs will skip until RENT_MIN_LAMPORTS set');
}

// ── PDA ────────────────────────────────────────────────────────────────────
const pda = (seeds, prog = fairId) => PublicKey.findProgramAddressSync(seeds, prog)[0];
const P = {
  config: pda([Buffer.from('config')]),
  burnVault: pda([Buffer.from('burn_vault')]),
  dividendVault: pda([Buffer.from('dividend_vault')]),
  liqVault: pda([Buffer.from('liq_vault')]),
  opsVault: pda([Buffer.from('ops_vault')]),
  devVault: pda([Buffer.from('dev_vault')]),
};
const tokenConfigPda = (mint) => pda([Buffer.from('token_config'), mint.toBuffer()]);
const receiptPda = (mint) => pda([Buffer.from('launch_receipt'), mint.toBuffer()]);
const allowedCurvePda = (prog, cfg) => pda([Buffer.from('allowed_curve'), prog.toBuffer(), cfg.toBuffer()]);
const allowedDammPda = (prog) => pda([Buffer.from('allowed_damm'), prog.toBuffer()]);
const dbcPoolAuthority = (prog) => pda([Buffer.from('pool_authority')], prog);
const dbcEventAuthority = (prog) => pda([Buffer.from('__event_authority')], prog);
const dbcTokenVault = (mint, pool, prog) => pda([Buffer.from('token_vault'), mint.toBuffer(), pool.toBuffer()], prog);

// ── 通用小工具 ──────────────────────────────────────────────────────────────
const isSoft = (e) => /NothingToSplit|VestingNothingClaimable|BelowThreshold|InsufficientVaultBalance|PoolAlreadyBound|LaunchNotRecorded|0x1791|6033|6011|InsufficientLiquidity|SlippageExceeded/i
  .test(`${e?.message ?? ''} ${(e?.logs ?? []).join(' ')}`);

async function ensureAta(owner, mint, prog) {
  const ata = getAssociatedTokenAddressSync(mint, owner, true, prog);
  if (!(await conn.getAccountInfo(ata))) {
    const tx = new Transaction().add(createAssociatedTokenAccountInstruction(payer.publicKey, ata, owner, mint, prog));
    await confirmSig(conn, await conn.sendTransaction(tx, [payer]));
    log('ata created', ata.toBase58(), 'for', owner.toBase58());
  }
  return ata;
}

const posCache = new Map();
async function findLockedPosition(dammPool) {
  const k = dammPool.toBase58();
  const hit = posCache.get(k);
  if (hit && Date.now() - hit.ts < 60_000) return hit.val;
  const accs = await conn.getProgramAccounts(DAMM_PROGRAM, {
    filters: [{ memcmp: { offset: 8, bytes: k } }],
  });
  const liqOf = (p) => BigInt(p.unlocked_liquidity?.toString?.() ?? 0)
    + BigInt(p.permanent_locked_liquidity?.toString?.() ?? 0)
    + BigInt(p.vested_liquidity?.toString?.() ?? 0);
  const candidates = accs
    .map((a) => ({ addr: a.pubkey, pos: cpAmmPkg.cpAmmCoder.accounts.decode('Position', a.account.data) }))
    .filter((p) => p.pos.nft_mint && p.pos.nft_mint.toBase58() !== DEFAULT)
    // 链上 bind_pool 现在要求永久锁定量 > 0，这里先按同一口径过滤，
    // 免得挑到一个空仓、bind 必然失败还每轮重试。
    .filter((p) => BigInt(p.pos.permanent_locked_liquidity?.toString?.() ?? 0) > 0n)
    .sort((a, b) => (liqOf(a.pos) < liqOf(b.pos) ? 1 : liqOf(a.pos) > liqOf(b.pos) ? -1 : 0));
  // 只认「本来就是我们的仓」：NFT 的持有者（owner）要么是 config PDA，
  // 要么是 DAMM 的 pool_authority（迁移时由它托管）。
  // 注意比的是 **owner**，不是 NFT 代币账户地址 —— 之前拿账户地址去比 PDA，永远不相等，
  // 这条腿一次都没成功过。
  // 第三方给这个池自建的 position 一律排除：否则按最大流动性挑，可能挑到攻击者的仓。
  const trusted = new Set([
    P.config.toBase58(),
    pda([Buffer.from('pool_authority')], DAMM_PROGRAM).toBase58(),
  ]);
  let val = null;
  for (const c of candidates) {
    const h = await nftOwnerOf(c.pos.nft_mint).catch(() => null);
    if (h && trusted.has(h)) { val = c; break; }
  }
  posCache.set(k, { ts: Date.now(), val });
  return val;
}

/** NFT 的持币账户（claimPoolFee / bind_pool 账户表要的 positionNftAccount）。 */
async function nftTokenAccount(nftMint) {
  const largest = await conn.getTokenLargestAccounts(nftMint).catch(() => null);
  return largest?.value?.find((a) => Number(a.amount) > 0)?.address ?? null;
}

/** NFT 的持有者地址（owner）。判断「仓是不是我们的」只能看这个。 */
async function nftOwnerOf(nftMint) {
  const acc = await nftTokenAccount(nftMint);
  if (!acc) return null;
  const info = await conn.getParsedAccountInfo(acc);
  return info.value?.data?.parsed?.info?.owner ?? null;
}

const cpEventAuthority = pda([Buffer.from('__event_authority')], DAMM_PROGRAM);
const dammPoolAuthority = typeof cpAmmPkg.derivePoolAuthority === 'function'
  ? cpAmmPkg.derivePoolAuthority()
  : pda([Buffer.from('pool_authority')], DAMM_PROGRAM);

// ── 表（白名单）读取：一个 (程序, 表) 一行，全部从链上读，不写死 ─────────────
async function loadCurves() {
  const rows = await fair.account.allowedCurve.all();
  return rows.map((r) => ({
    addr: r.publicKey,
    a: r.account,
    dbcProgram: r.account.dbcProgram,
    dbcConfig: r.account.dbcConfig,
  })).filter((r) => r.a.active);
}

async function loadConfig() {
  return fair.account.config.fetch(P.config);
}

// ── ① 没有"发射腿" ─────────────────────────────────────────────────────────
// 建池 → 转 creator 给 token_config PDA → create_child_token，这三步都在网页端由用户本人签。
// 原因只有一条：后两步的签名者就是 TokenConfig.creator（fees.rs 里 85% 按它分账），
// keeper 代签就把用户的钱记到了 keeper 头上。所以 keeper 从 TokenConfig 出现的那一刻接手，
// 见 ② 起的各条腿。池子的存在与否不是归属判据，池的 creator 字段才是。

// ── ② 毕业 sweep：迁移 → NFT 归 config → withdrawLeftover → bind_pool ─────────
async function migrateAndBind(pool, ps) {
  const mint = ps.baseMint;
  const isMother = (await loadConfig()).motherMint.equals(mint);
  const r = rec(mint.toBase58());

  if (!ps.isMigrated) {
    const res = await dbc.migration.migrateToDammV2({ payer: payer.publicKey, pool, dammConfig: DAMM_CONFIG });
    await provider.sendAndConfirm(res.transaction, [res.firstPositionNftKeypair, res.secondPositionNftKeypair].filter(Boolean));
    log('GRAD MIGRATED', pool.toBase58());
    ps = (await dbc.state.getPool(pool)).poolState;
    r.skipMigrate = false;
    save();
  }

  const dammPool = ps.dammV2Pool ?? ps.dammPool;
  if (!dammPool || dammPool.toBase58() === DEFAULT) { log('GRAD: dammPool unresolved, defer', pool.toBase58()); return; }
  r.dammPool = dammPool.toBase58();

  // 领池费时 config 是唯一的签名者 → position 的 NFT 必须落在 config 名下的账户里（母子同规矩）。
  // 这个账户由 DBC 迁移时建、authority 就是 config（PDA），链下签不动、也转不进 ATA，
  // 所以这里不做转账，只认「那只账户 + data 三项对得上」，bind 的 remaining[0] 直接传它。
  if (!r.nftMoved) {
    const picked = await findLockedPosition(dammPool);
    if (!picked) { log('GRAD: no position yet, defer', pool.toBase58()); return; }
    const holder = await nftTokenAccount(picked.pos.nft_mint);
    if (!holder) { log('GRAD: nft holder unknown, defer'); return; }
    const owner = await conn.getParsedAccountInfo(holder);
    const curOwner = owner.value?.data?.parsed?.info?.owner;
    if (curOwner !== P.config.toBase58()) {
      log('GRAD: nft owner is not config, defer', String(curOwner).slice(0, 12));
      return;
    }
    r.nftAcc = holder.toBase58();
    r.nftMoved = true;
    save();
  }

  // leftover：母币 5% 的唯一出口；子币 leftover=0，撞 6026 就当已完成。
  if (!r.withdrawn) {
    try {
      const tx = await dbc.migration.withdrawLeftover({ payer: payer.publicKey, pool });
      await provider.sendAndConfirm(tx, []);
      log('LEFT OVER WITHDRAWN', pool.toBase58());
    } catch (e) {
      const m = String(e?.message ?? '');
      if (!/6026|LeftoverHasBeenWithdraw|already/i.test(m)) { log('leftover failed', pool.toBase58(), m.slice(0, 140)); return; }
      log('leftover already withdrawn, skip');
    }
    r.withdrawn = true;
    save();
  }

  // bind_pool：绑池 + 永久锁 position + 母币释放时钟起跑。
  const tc = await fair.account.tokenConfig.fetch(tokenConfigPda(mint));
  if (!tc.pool.equals(PublicKey.default)) { r.bound = true; save(); return; }
  const picked = await findLockedPosition(dammPool);
  if (!picked) { log('bind: no position, defer'); return; }
  const st = await amm.fetchPoolState(dammPool);
  const tokenAIsMint = st.tokenAMint.equals(mint);
  try {
    await provider.sendAndConfirm(await fair.methods.bindPool().accounts({
      config: P.config,
      tokenConfig: tokenConfigPda(mint),
      mint,
      allowedDamm: allowedDammPda(DAMM_PROGRAM),
      dammProgram: DAMM_PROGRAM,
      pool: dammPool,
      position: picked.addr,
      positionNft: picked.pos.nft_mint,
      vaultA: st.tokenAVault,
      vaultB: st.tokenBVault,
      tokenAProgram: tokenAIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
      tokenBProgram: tokenAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
    }).remainingAccounts([
      {
        // 这枚 NFT 的持币账户（DBC 迁移时建、owner 就是 config）。
        // 链上核的是 data：mint / owner=config / amount=1，外加账户归 token 程序。
        pubkey: new PublicKey(r.nftAcc ?? (await nftTokenAccount(picked.pos.nft_mint)).toBase58()),
        isSigner: false,
        isWritable: false,
      },
      {
        // DBC 曲线池：链上用它的 owner 推导 DBC 的 pool_authority，再校验 DAMM 池的 creator，
        // 把「只能绑 DBC 迁移出来的那个池」钉死。
        pubkey: tc.curvePool,
        isSigner: false,
        isWritable: false,
      },
    ]).transaction(), []);
    r.bound = true;
    save();
    log('POOL BOUND', mint.toBase58(), dammPool.toBase58(), isMother ? '(mother, vesting clock started)' : '');
  } catch (e) {
    log('bind failed', mint.toBase58(), e.message?.slice(0, 160));
  }
}

async function sweepGraduation() {
  const cfg = await loadConfig();
  let ready = 0;
  for (const cur of await loadCurves()) {
    const pools = await dbc.state.getPoolsByConfig(cur.dbcConfig);
    const thr = Number((await dbc.state.getPoolConfig(cur.dbcConfig)).migrationQuoteThreshold.toString());
    for (const { publicKey: pool, account } of pools) {
      const ps = account.poolState;
      // 只为「我们注册过的池」付迁移费：没有 TokenConfig 的池是别人在同一张白名单表下
      // 自建的，替它跑迁移、付手续费，本平台一分钱都拿不到。
      if (!(await conn.getAccountInfo(tokenConfigPda(ps.baseMint)))) {
        log('GRAD skip unregistered pool', pool.toBase58());
        continue;
      }
      if (ps.isMigrated) {
        continue; // 已迁移的交给 bind 腿去补（下面单独扫）
      }
      const prog = Number(ps.migrationProgress.toString());
      const quote = Number(ps.quoteReserve.toString());
      if (prog >= 2) { ready++; try { await migrateAndBind(pool, ps); } catch (e) { if (!isSoft(e)) log('GRAD failed', pool.toBase58(), e.message?.slice(0, 120)); } continue; }
      // 差最后一点：base 已卖空时只能 PartialFill 补一笔跨阈值（v0 实测）。
      if (thr > 0 && quote >= thr - 1) {
        try {
          const remaining = Math.max(1, thr - quote);
          const tx = await dbc.pool.swap2({ owner: payer.publicKey, payer: payer.publicKey, pool,
            swapBaseForQuote: false, referralTokenAccount: null, swapMode: SwapMode.PartialFill,
            amountIn: new BN(remaining + 1000), minimumAmountOut: new BN(0) });
          await provider.sendAndConfirm(tx, []);
          const ps2 = (await dbc.state.getPool(pool)).poolState;
          log('GRAD nudge', pool.toBase58(), 'quote=', ps2.quoteReserve.toString(), 'progress=', Number(ps2.migrationProgress.toString()));
          if (Number(ps2.migrationProgress.toString()) >= 2 && !ps2.isMigrated) await migrateAndBind(pool, ps2);
        } catch (e) { if (!isSoft(e)) log('GRAD nudge failed', pool.toBase58(), e.message?.slice(0, 120)); }
      }
    }
  }
  // 已迁移但没 bind 的（跨重启补齐）。判据只认链上：迁移是否落链看 DBC 池状态，
  // DAMM 池地址也从池状态里读，不再依赖本地记录里的 dammPool —— 否则「迁移已上链、
  // 进程在保存 dammPool 之前崩掉」会让两边都跳过，池子永远绑不上。
  const tcs = await fair.account.tokenConfig.all();
  for (const { publicKey: tcAddr, account: tc } of tcs) {
    if (tc.migrated) continue;
    const ps = (await dbc.state.getPool(tc.curvePool)).poolState;
    if (!ps.isMigrated) continue;
    const damm = ps.dammV2Pool ?? ps.dammPool;
    if (!damm || damm.toBase58() === DEFAULT) continue;
    const r = rec(tc.mint.toBase58());
    if (r.dammPool !== damm.toBase58()) { r.dammPool = damm.toBase58(); save(); }
    try { await migrateAndBind(tc.curvePool, ps); } catch (e) { if (!isSoft(e)) log('GRAD catch-up failed', tc.mint.toBase58(), e.message?.slice(0, 120)); }
  }
  log(`GRAD sweep done: ${ready} newly ready`);
}

// ── ③ 领费：曲线费 → TokenConfig；池费 → TokenConfig（config 签名）───────────
async function claimCurveFees(tcAddr, tc, cur) {
  const mint = tc.mint;
  const pool = tc.curvePool;
  if (!pool || pool.toBase58() === DEFAULT) return;
  const prog = cur.dbcProgram;
  const cfgKey = tc.curveConfig;
  // creator 侧 ATA 跟着池 creator 走：母币池 creator = config PDA，子币池 creator = 该币 token_config。
  // 传错一侧合约会直接 VaultMismatch，所以这里必须按 isMother 分流。
  const owner = tc.isMother ? P.config : tcAddr;
  const baseAta = await ensureAta(owner, mint, TOKEN_2022_PROGRAM_ID);
  const wsolAta = getAssociatedTokenAddressSync(WSOL, owner, true, TOKEN_PROGRAM_ID); // 领完会被关掉，不必预建
  await provider.sendAndConfirm(await fair.methods.claimCurveFees().accounts({
    payer: payer.publicKey,
    config: P.config,
    tokenConfig: tcAddr,
    mint,
    allowedCurve: allowedCurvePda(prog, cfgKey),
    dbcProgram: prog,
    dbcConfig: cfgKey,
    dbcPool: pool,
    dbcPoolAuthority: dbcPoolAuthority(prog),
    dbcEventAuthority: dbcEventAuthority(prog),
    baseVault: dbcTokenVault(mint, pool, prog),
    quoteVault: dbcTokenVault(WSOL, pool, prog),
    creatorBaseAta: baseAta,
    creatorWsolAta: wsolAta,
    wsolMint: WSOL,
    tokenProgram: TOKEN_2022_PROGRAM_ID,
    quoteTokenProgram: TOKEN_PROGRAM_ID,
    associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
    systemProgram: SystemProgram.programId,
  }).transaction(), []);
  log('CURVE FEES CLAIMED', mint.toBase58());
}

async function claimPoolFee(tcAddr, tc) {
  const mint = tc.mint;
  if (!tc.pool || tc.pool.toBase58() === DEFAULT) return;
  const picked = await findLockedPosition(tc.pool);
  if (!picked) return;
  const nftAcc = await nftTokenAccount(picked.pos.nft_mint);
  if (!nftAcc) { log('pool fee: nft holder unknown', mint.toBase58()); return; }
  // 币侧收款 ATA 跟着 position NFT 的持有者走：母币是 config、子币是这枚币自己的 token_config
  // （链上 pair_ata 的 owner 约束按 is_mother 分流，传错一侧直接 6041）。
  const feeOwner = tc.isMother ? P.config : tcAddr;
  const pairAta = await ensureAta(feeOwner, mint, TOKEN_2022_PROGRAM_ID);
  // WSOL 通道是这枚币自己的 ATA（owner = token_config），地址由 (token_config, WSOL) 唯一确定。
  // 不预建：合约会用 token_config 自己的租金补建、领完立刻关账，租金原路退回。
  const wsolAta = getAssociatedTokenAddressSync(WSOL, tcAddr, true, TOKEN_PROGRAM_ID);
  const st = await amm.fetchPoolState(tc.pool);
  const tokenAIsMint = st.tokenAMint.equals(mint);
  try {
    await provider.sendAndConfirm(await fair.methods.claimPoolFee().accounts({
      config: P.config,
      tokenConfig: tcAddr,
      fairMint: mint,
      wsolMint: WSOL,
      wsolAta,
      pairAta,
      allowedDamm: allowedDammPda(DAMM_PROGRAM),
      dammProgram: DAMM_PROGRAM,
      pool: tc.pool,
      poolAuthority: dammPoolAuthority,
      tokenAVault: st.tokenAVault,
      tokenBVault: st.tokenBVault,
      position: tc.position,
      positionNftAccount: nftAcc,
      eventAuthority: cpEventAuthority,
      tokenAProgram: tokenAIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
      tokenBProgram: tokenAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
      associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
      payer: payer.publicKey,
      systemProgram: SystemProgram.programId,
    }).transaction(), []);
    log('POOL FEES CLAIMED', mint.toBase58());
  } catch (e) {
    if (isSoft(e)) return;
    log('pool fee failed', mint.toBase58(), e.message?.slice(0, 140));
  }
}

/** 应计可提 SOL 费 ＝ 曲线 creatorQuoteFee ＋ DAMM 仓 WSOL 侧 pending。 */
async function accrued(tc, cur) {
  let fee = 0;
  if (tc.curvePool && tc.curvePool.toBase58() !== DEFAULT) {
    try { fee += Number((await dbc.state.getPool(tc.curvePool)).poolState.creatorQuoteFee?.toString?.() ?? 0); } catch {}
  }
  if (tc.pool && tc.pool.toBase58() !== DEFAULT) {
    try {
      const picked = await findLockedPosition(tc.pool);
      if (picked) {
        const st = await amm.fetchPoolState(tc.pool);
        const wsolSide = st.tokenAMint.equals(WSOL) ? picked.pos.fee_a_pending : picked.pos.fee_b_pending;
        fee += Number(wsolSide?.toString?.() ?? 0);
      }
    } catch {}
  }
  return fee;
}

async function lastTradeTime(addr) {
  try { return (await conn.getSignaturesForAddress(addr, { limit: 1 }))[0]?.blockTime ?? 0; } catch { return 0; }
}

let lastHarvest = 0;
async function harvest() {
  const now = Date.now();
  const cfg = await loadConfig();
  const curves = await loadCurves();
  const tcs = await fair.account.tokenConfig.all();
  const targets = tcs.map(({ publicKey: tcAddr, account: tc }) => ({ tcAddr, tc }));
  const due = targets.filter((t) => (hstate[t.tcAddr.toBase58()]?.nextAt ?? 0) <= now)
    .sort((a, b) => (hstate[a.tcAddr.toBase58()]?.nextAt ?? 0) - (hstate[b.tcAddr.toBase58()]?.nextAt ?? 0))
    .slice(0, HARVEST_BATCH);
  log(`HARVEST tick: ${targets.length} mints, ${due.length} due`);

  for (const { tcAddr, tc } of due) {
    const key = tcAddr.toBase58();
    const cur = curves.find((c) => c.dbcConfig.equals(tc.curveConfig));
    const tradeAddr = (tc.pool && tc.pool.toBase58() !== DEFAULT) ? tc.pool : tc.curvePool;
    const lastTrade = await lastTradeTime(tradeAddr);
    const dormant = lastTrade > 0 && (now - lastTrade * 1000) > DORMANT_AFTER_MS;
    const min = tc.isMother ? MOTHER_MIN : CHILD_MIN;
    try {
      const fee = await accrued(tc, cur);
      if (fee >= min) {
        if (cur) await claimCurveFees(tcAddr, tc, cur).catch((e) => { if (!isSoft(e)) log('curve claim failed', key, e.message?.slice(0, 120)); });
        await claimPoolFee(tcAddr, tc);
        log(`HARVEST claimed ${tc.isMother ? 'mother' : 'child'} ${tc.mint.toBase58()} fee=${(fee / 1e9).toFixed(4)} SOL`);
      } else {
        log(`HARVEST skip ${key} fee=${(fee / 1e9).toFixed(4)} < min ${(min / 1e9).toFixed(3)} SOL`);
      }
    } catch (e) {
      if (!isSoft(e)) log(`HARVEST ${key} failed`, e.message?.slice(0, 140));
    }
    hstate[key] = { nextAt: now + (dormant ? DORMANT_MS : HARVEST_MS), lastTradeAt: lastTrade * 1000, dormant };
    saveH();
  }
  lastHarvest = now;
}

// ── ④ 分账 ─────────────────────────────────────────────────────────────────
let lastSplit = 0;
async function splitAll() {
  const tcs = await fair.account.tokenConfig.all();
  for (const { publicKey: tcAddr, account: tc } of tcs) {
    const bal = await conn.getBalance(tcAddr);
    const rent = await conn.getMinimumBalanceForRentExemption((await conn.getAccountInfo(tcAddr)).data.length);
    if (bal <= rent) continue;
    try {
      if (tc.isMother) {
        await provider.sendAndConfirm(await fair.methods.splitMotherFees().accounts({
          config: P.config, tokenConfig: tcAddr,
          burnVault: P.burnVault, dividendVault: P.dividendVault, liqVault: P.liqVault, opsVault: P.opsVault,
        }).transaction(), []);
      } else {
        const dest = tc.exitMode.external ? tc.exitProgram
          : tc.exitMode.motherLiquidity ? P.liqVault : tc.creator;
        const b = fair.methods.splitChildFees().accounts({
          config: P.config, tokenConfig: tcAddr,
          burnVault: P.burnVault, liqVault: P.liqVault,
          creatorDest: dest,
          exitProgram: tc.exitMode.external ? tc.exitProgram : null,
        });
        await provider.sendAndConfirm(await b.transaction(), []);
      }
      log('SPLIT', tc.isMother ? 'mother' : 'child', tc.mint.toBase58(), 'lamports', bal - rent);
    } catch (e) {
      if (!isSoft(e)) log('split failed', tc.mint.toBase58(), e.message?.slice(0, 140));
    }
  }
  lastSplit = Date.now();
}

// ── ⑤ 回购销毁 ──────────────────────────────────────────────────────────────
let lastBurn = 0;
async function burn() {
  if (!RENT_MIN_TRUSTED) { log('burn: rent floor untrusted, skip'); return; }
  const cfg = await loadConfig();
  if (cfg.motherMint.equals(PublicKey.default)) { log('burn: mother mint missing, skip'); return; }
  const tcAddr = tokenConfigPda(cfg.motherMint);
  const tc = await fair.account.tokenConfig.fetch(tcAddr);
  if (!tc.pool || tc.pool.toBase58() === DEFAULT) { log('burn: mother pool not bound, skip'); return; }
  const bal = BigInt(await conn.getBalance(P.burnVault));
  if (bal <= BigInt(RENT_MIN)) { log('burn: burn_vault at rent floor, skip'); return; }
  const st = await amm.fetchPoolState(tc.pool);
  // WSOL 通道 = 母币自己的 ATA（owner = token_config）；合约自己建、自己关，不预建。
  const wsolAta = getAssociatedTokenAddressSync(WSOL, tcAddr, true, TOKEN_PROGRAM_ID);
  const pairAta = await ensureAta(P.config, cfg.motherMint, TOKEN_2022_PROGRAM_ID);
  // 合约是「先拿 burn_vault 的租金建 WSOL 通道、再读剩余 lamports 当买入金额」，
  // 所以报价也要按「余额 − 一份租金」算，用全额报价会把 min_out 抬到实际换不出的水平。
  const inAmt = bal - BigInt(RENT_MIN);
  if (inAmt <= 0n) { log('burn: nothing left after rent, skip'); return; }
  const q = amm.getQuote({
    inAmount: new BN(inAmt.toString()), inputTokenMint: WSOL, slippage: 300, poolState: st,
    currentTime: Math.floor(Date.now() / 1000), currentSlot: 0, tokenADecimal: 6, tokenBDecimal: 9,
  });
  const minOut = BigInt(q.minSwapOutAmount.toString());
  const tokenAIsMint = st.tokenAMint.equals(cfg.motherMint);
  try {
    await provider.sendAndConfirm(await fair.methods.burnBuyback(new BN(minOut.toString())).accounts({
      config: P.config, tokenConfig: tcAddr, burnVault: P.burnVault,
      motherMint: cfg.motherMint, wsolMint: WSOL, wsolAta, pairAta,
      allowedDamm: allowedDammPda(DAMM_PROGRAM), dammProgram: DAMM_PROGRAM,
      pool: tc.pool, poolAuthority: dammPoolAuthority,
      tokenAVault: st.tokenAVault, tokenBVault: st.tokenBVault, eventAuthority: cpEventAuthority,
      tokenAProgram: tokenAIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
      tokenBProgram: tokenAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
      associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
      payer: payer.publicKey,
      systemProgram: SystemProgram.programId,
    }).transaction(), []);
    log('BURNED', (Number(bal) / 1e9).toFixed(4), 'SOL worth');
  } catch (e) {
    if (!isSoft(e)) log('burn failed', e.message?.slice(0, 140));
  }
  lastBurn = Date.now();
}

// ── ⑥ 加池（liq_vault → 买一半 + 另一半配对，一次调用）─────────────────────
/** 报价口径照搬 v0 `add-liquidity.mjs`：买半在指令内部先执行，所以按「买后价」算 delta。 */
async function quoteLiquidity(pool, solAmount, fairMint) {
  const st = await amm.fetchPoolState(pool);
  const buyPart = (solAmount * 5000n) / 10000n;
  const keepPart = solAmount - buyPart;
  const bal = async (k) => BigInt((await conn.getTokenAccountBalance(new PublicKey(k))).value.amount);
  const tokenAIsMint = st.tokenAMint.equals(fairMint);
  const fairReserve = await bal((tokenAIsMint ? st.tokenAVault : st.tokenBVault).toString());
  const solReserve = await bal((tokenAIsMint ? st.tokenBVault : st.tokenAVault).toString());
  const postSqrt = solReserve > 0n
    ? (BigInt(st.sqrtPrice.toString()) * (solReserve + buyPart)) / solReserve
    : BigInt(st.sqrtPrice.toString());
  const budget = (keepPart * 97n) / 100n;
  const deltaRaw = BigInt(cpAmmPkg.getLiquidityDeltaFromAmountB(
    new BN(budget.toString()), new BN(cpAmmPkg.MIN_SQRT_PRICE.toString()),
    new BN(postSqrt.toString()), st.collectFeeMode).toString());
  const grossB = BigInt(cpAmmPkg.getAmountBFromLiquidityDelta(
    new BN(cpAmmPkg.MIN_SQRT_PRICE.toString()), new BN(postSqrt.toString()),
    new BN(deltaRaw.toString()), 1, st.collectFeeMode).toString());
  const delta = grossB > keepPart ? (deltaRaw * keepPart) / grossB : deltaRaw;
  const needA = BigInt(cpAmmPkg.getAmountAFromLiquidityDelta(
    new BN(postSqrt.toString()), new BN(cpAmmPkg.MAX_SQRT_PRICE.toString()),
    new BN(delta.toString()), 1, st.collectFeeMode).toString());
  const rawOut = fairReserve > 0n && solReserve > 0n ? (fairReserve * buyPart) / (solReserve + buyPart) : 0n;
  return {
    buyPart, keepPart, delta,
    tokenAMax: (needA * 105n) / 100n,
    tokenBMax: (keepPart * 105n) / 100n,
    minFairOut: (rawOut * (10000n - TOL_BPS)) / 10000n,
  };
}

let lastLiq = 0;
async function addLiquidity() {
  if (!ADD_LIQ_ON) return;
  if (!RENT_MIN_TRUSTED) { log('liq: rent floor untrusted, skip'); return; }
  const cfg = await loadConfig();
  if (cfg.motherMint.equals(PublicKey.default)) return;
  const tcAddr = tokenConfigPda(cfg.motherMint);
  const tc = await fair.account.tokenConfig.fetch(tcAddr);
  if (!tc.pool || tc.pool.toBase58() === DEFAULT) return;
  const vaultBal = BigInt(await conn.getBalance(P.liqVault));
  // 档位写死：一次就是 5 SOL（2.5 买 FAIR + 2.5 直接配对），合约是等值检查、没有上下限。
  // 金库里必须攒够「一档 + 一份租金」，否则这一笔连建通道的租金都出不起。
  const STEP = 5_000_000_000n;
  if (vaultBal <= STEP + BigInt(RENT_MIN)) { log('liq: liq_vault below one step, skip'); return; }
  const spend = STEP;
  const plan = await quoteLiquidity(tc.pool, spend, cfg.motherMint);
  const st = await amm.fetchPoolState(tc.pool);
  const tokenAIsMint = st.tokenAMint.equals(cfg.motherMint);
  // WSOL 通道 = 母币自己的 ATA（owner = token_config）；合约自己建、加完池自己关回 liq_vault。
  const wsolAta = getAssociatedTokenAddressSync(WSOL, tcAddr, true, TOKEN_PROGRAM_ID);
  const pairAta = await ensureAta(P.config, cfg.motherMint, TOKEN_2022_PROGRAM_ID);
  // 已有 position 时必须复用它（加池也强制永久锁），只有首次才新铸 NFT。
  const needNew = !tc.position || tc.position.toBase58() === DEFAULT;
  let position, positionNftAccount, nftMint, nftSigners = [];
  if (needNew) {
    const nft = Keypair.generate();
    position = cpAmmPkg.derivePositionAddress
      ? cpAmmPkg.derivePositionAddress(nft.publicKey)
      : pda([Buffer.from('position'), nft.publicKey.toBuffer()], DAMM_PROGRAM);
    positionNftAccount = cpAmmPkg.derivePositionNftAccount
      ? cpAmmPkg.derivePositionNftAccount(nft.publicKey)
      : pda([Buffer.from('position_nft_account'), nft.publicKey.toBuffer()], DAMM_PROGRAM);
    nftMint = nft.publicKey;
    nftSigners = [nft];
  } else {
    position = tc.position;
    nftMint = tc.positionNft;
    const holders = await conn.getTokenAccountsByOwner(P.config, { mint: nftMint });
    positionNftAccount = holders.value[0]?.pubkey;
    if (!positionNftAccount) { log('liq: position NFT account not found, skip'); return; }
  }
  try {
    await provider.sendAndConfirm(await fair.methods.addLiquidityVault(
      new BN(spend.toString()),
      new BN(plan.delta.toString()), new BN(plan.tokenAMax.toString()),
      new BN(plan.tokenBMax.toString()), new BN(plan.minFairOut.toString()),
    ).accounts({
      config: P.config, tokenConfig: tcAddr, liqVault: P.liqVault,
      fairMint: cfg.motherMint, wsolMint: WSOL, wsolAta, pairAta,
      allowedDamm: allowedDammPda(DAMM_PROGRAM), dammProgram: DAMM_PROGRAM,
      pool: tc.pool, poolAuthority: dammPoolAuthority,
      tokenAVault: st.tokenAVault, tokenBVault: st.tokenBVault, eventAuthority: cpEventAuthority,
      position, positionNftAccount, positionNftMint: nftMint, payer: payer.publicKey,
      nftTokenProgram: TOKEN_2022_PROGRAM_ID,
      tokenAProgram: tokenAIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
      tokenBProgram: tokenAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
      associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
      systemProgram: SystemProgram.programId,
    }).signers(nftSigners).transaction(), nftSigners);
    log('LIQ ADDED', (Number(spend) / 1e9).toFixed(4), 'SOL');
  } catch (e) {
    if (!isSoft(e)) log('liq failed', e.message?.slice(0, 160));
  }
  lastLiq = Date.now();
}

// ── ⑦ dev 5% 释放 ───────────────────────────────────────────────────────────
let lastVest = 0;
async function vest() {
  const cfg = await loadConfig();
  if (cfg.motherMint.equals(PublicKey.default) || cfg.motherCreatedAt.toString() === '0') return;
  const now = BigInt(Math.floor(Date.now() / 1000));
  const start = BigInt(cfg.motherCreatedAt.toString());
  // 与合约同口径：180 天悬崖之后，每满 30 天放一期、共 10 期，期内累计可领量停在上一个整期。
  // 之前按连续线性算，会在第 209 天就去领「合约还不认」的额度 —— 每次都白跑一笔失败交易。
  const cliffSecs = 180n * 86400n;
  const periodSecs = 30n * 86400n;
  const elapsed = now - start - cliffSecs;
  if (elapsed <= 0n) { log('vest: still in 180d cliff, skip'); return; }
  const total = (1_000_000_000n * 1_000_000n * 500n) / 10_000n;
  let periods = elapsed / periodSecs;
  if (periods > 10n) periods = 10n;
  const vested = (total * periods) / 10n;
  const claimable = vested - BigInt(cfg.devReleased.toString());
  if (claimable <= 0n) { log('vest: nothing claimable, skip'); return; }
  const devAta = getAssociatedTokenAddressSync(cfg.motherMint, P.devVault, true, TOKEN_2022_PROGRAM_ID);
  if (!(await conn.getAccountInfo(devAta))) { log('vest: dev_vault_ata missing (leftover not withdrawn?), skip'); return; }
  const benAta = await ensureAta(cfg.devBeneficiary, cfg.motherMint, TOKEN_2022_PROGRAM_ID);
  try {
    await provider.sendAndConfirm(await fair.methods.harvestDevVesting().accounts({
      config: P.config, motherMint: cfg.motherMint, devVault: P.devVault,
      devVaultAta: devAta, beneficiaryAta: benAta, tokenProgram: TOKEN_2022_PROGRAM_ID,
    }).transaction(), []);
    log('DEV VESTED', claimable.toString());
  } catch (e) {
    if (!isSoft(e)) log('vest failed', e.message?.slice(0, 140));
  }
  lastVest = Date.now();
}

// ── ⑧ 运营归集 ─────────────────────────────────────────────────────────────
let lastOps = 0;
async function ops() {
  const bal = await conn.getBalance(P.opsVault);
  if (bal <= RENT_MIN) { log('ops: at rent floor, skip'); return; }
  const cfg = await loadConfig();
  if (cfg.opsOwner.equals(PublicKey.default)) return;
  try {
    await provider.sendAndConfirm(await fair.methods.sweepOpsVault().accounts({
      config: P.config, opsVault: P.opsVault, opsOwner: cfg.opsOwner,
      systemProgram: SystemProgram.programId,
    }).transaction(), []);
    log('OPS SWEPT', (bal / 1e9).toFixed(4), 'SOL →', cfg.opsOwner.toBase58());
  } catch (e) {
    if (!isSoft(e)) log('ops failed', e.message?.slice(0, 140));
  }
  lastOps = Date.now();
}

// ── 主循环 ─────────────────────────────────────────────────────────────────
// 运营权与热钥解耦：keeper 跑的每一条腿（领费、分账、销毁、加池、归集、释放）都是
// 无许可的，链上不要求 payer == admin。所以 admin 一旦交给多签，keeper 照样能跑，
// 这里只做提示，不再以「admin 必须是热钥」为前提退出。
async function assertCustody() {
  const cfg = await loadConfig();
  if (!cfg.admin.equals(payer.publicKey)) {
    if (!warnedCustody) {
      log(`NOTE admin on-chain = ${cfg.admin.toBase58()}（不是 keeper 热钥 ${payer.publicKey.toBase58()}）：`
        + '全部腿都是无许可的，继续运行；需要 admin 签名的动作请用多签手动执行');
      warnedCustody = true;
    }
  }
}
let warnedCustody = false;

async function tick() {
  const cfg = await loadConfig();
  await assertCustody();
  if (cfg.paused) { log('config.paused → 只监控不动手'); return; }
  if (Date.now() - lastGrad >= GRAD_MS) { lastGrad = Date.now(); await sweepGraduation(); }
  if (Date.now() - lastHarvest >= HARVEST_MS) await harvest();
  if (Date.now() - lastSplit >= SPLIT_MS) await splitAll();
  if (Date.now() - lastBurn >= BURN_MS) await burn();
  if (Date.now() - lastLiq >= ADD_LIQ_MS) await addLiquidity();
  if (Date.now() - lastVest >= VEST_MS) await vest();
  if (Date.now() - lastOps >= OPS_MS) await ops();
}
let lastGrad = 0;

/** RPC 可能带 API key，日志只显示协议 + 主机名。 */
function rpcLabel(u) {
  try { const x = new URL(u); return `${x.protocol}//${x.host}`; } catch { return '<unparsable-rpc>'; }
}

log('v1 keeper up | rpc', rpcLabel(RPC), '| fair', fairId.toBase58(), '| payer', payer.publicKey.toBase58(),
  '| dammConfig', DAMM_CONFIG.toBase58());

await assertCustody();
if (Number(process.env.SWEEP_ONCE || 0)) { await sweepGraduation(); log('SWEEP_ONCE done'); process.exit(0); }
if (Number(process.env.HARVEST_ONCE || 0)) { await harvest(); log('HARVEST_ONCE done'); process.exit(0); }
if (Number(process.env.SPLIT_ONCE || 0)) { await splitAll(); log('SPLIT_ONCE done'); process.exit(0); }

let fails = 0;
while (true) {
  try { await tick(); fails = 0; }
  catch (e) {
    if (isSoft(e)) { log(`soft: ${e.message?.slice(0, 120)} — keep polling`); await new Promise((r) => setTimeout(r, POLL_MS)); continue; }
    fails++;
    log(`FAIL #${fails}: ${e.message?.slice(0, 160)}`);
    if (fails >= MAX_FAIL) { log('too many failures, exiting'); process.exit(1); }
    await new Promise((r) => setTimeout(r, Math.min(POLL_MS * 2 ** Math.min(fails, 4), 300_000)));
    continue;
  }
  await new Promise((r) => setTimeout(r, POLL_MS));
}
