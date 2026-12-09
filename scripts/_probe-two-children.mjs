// 多子币独立性：两枚子币各自 bind → 各自造成交 → 各自 claim_pool_fee → 各自 split 85/10/5
// 并逐条验证「A 的账户拼到 B 上一定被拒」，证明每枚子币是完全独立的个体。
import fs from 'fs';
import BN from 'bn.js';
import * as anchorPkg from '@coral-xyz/anchor';
import { Connection, Keypair, PublicKey, SystemProgram, Transaction } from '@solana/web3.js';
import {
  getAssociatedTokenAddressSync, createAssociatedTokenAccountIdempotentInstruction,
  TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID, ASSOCIATED_TOKEN_PROGRAM_ID,
} from '@solana/spl-token';
import cpAmmPkg from '@meteora-ag/cp-amm-sdk';
const anchor = anchorPkg.default ?? anchorPkg;
const { CpAmm, cpAmmCoder, derivePoolAuthority } = cpAmmPkg;

const conn = new Connection(process.env.RPC || 'http://127.0.0.1:8899', 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(process.env.PAYER_KEY || '/mnt/d/flpwe3/flp-curve-lab/keys/admin.json', 'utf8'))));
const idl = JSON.parse(fs.readFileSync('/mnt/d/fair/program/target/idl/fair_core.json', 'utf8'));
const fairId = new PublicKey(idl.address);
const provider = new anchor.AnchorProvider(conn, new anchor.Wallet(payer), { commitment: 'confirmed' });
const sendOk = async (tx, signers = []) => {
  tx.recentBlockhash = (await conn.getLatestBlockhash()).blockhash;
  tx.feePayer = payer.publicKey;
  tx.partialSign(payer, ...signers);
  const sig = await conn.sendRawTransaction(tx.serialize(), { skipPreflight: false, maxRetries: 5 });
  for (let i = 0; i < 90; i++) {
    const st = (await conn.getSignatureStatuses([sig])).value[0];
    if (st?.err) throw new Error('tx err ' + JSON.stringify(st.err) + ' ' + sig);
    if (st?.confirmationStatus) return sig;
    await new Promise((r) => setTimeout(r, 1000));
  }
  throw new Error('unconfirmed ' + sig);
};
const sendExpectFail = async (tx, signers = []) => {
  tx.recentBlockhash = (await conn.getLatestBlockhash()).blockhash;
  tx.feePayer = payer.publicKey;
  tx.partialSign(payer, ...signers);
  const sig = await conn.sendRawTransaction(tx.serialize(), { skipPreflight: true, maxRetries: 3 });
  for (let i = 0; i < 60; i++) {
    const st = (await conn.getSignatureStatuses([sig])).value[0];
    if (st?.err) return st.err;
    if (st?.confirmationStatus) return null;
    await new Promise((r) => setTimeout(r, 800));
  }
  return 'timeout';
};
const codeOf = (err) => { try { const c = err?.InstructionError?.[1]?.Custom; return c ?? -1; } catch (e) { return -1; } };
const NUM = { 6018: 'CurveShapeMismatch', 6025: 'PoolNotBound', 6026: 'PoolAlreadyBound', 6029: 'VaultMismatch', 6041: 'InvalidParameter', 6043: 'InvalidPosition' };
const fair = new anchor.Program(idl, provider);
const amm = new CpAmm(conn);
const pda = (seeds, prog = fairId) => PublicKey.findProgramAddressSync(seeds, prog)[0];

const WSOL = new PublicKey('So11111111111111111111111111111111111111112');
const DAMM = new PublicKey('cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const CONFIG = pda([Buffer.from('config')]);
const BURN_VAULT = pda([Buffer.from('burn_vault')]);
const LIQ_VAULT = pda([Buffer.from('liq_vault')]);
const DAMM_AUTH = derivePoolAuthority();
const EVENT_AUTH = pda([Buffer.from('__event_authority')], DAMM);

const fails = [];
const ok = (n, c, d = '') => { c ? console.log(`PASS  ${n}${d ? ' ' + d : ''}`) : (fails.push(n), console.log(`FAIL  ${n} ${d}`)); };
const sol = (v) => (Number(v) / 1e9).toFixed(6);
const bal = async (k) => BigInt(await conn.getBalance(k));

// 两枚子币的 mint 固定在本地密钥文件里（local-child-e2e 用 CHILD_SLOT=0 / 1 各生成一枚）
const KEY_DIR = process.env.FAIR_KEYS_DIR || `${process.env.HOME}/.fair-keys-v1-local`;
const readMint = (slot) => Keypair.fromSecretKey(Uint8Array.from(
  JSON.parse(fs.readFileSync(`${KEY_DIR}/v1-child-mint-${slot}.json`, 'utf8')))).publicKey;
const MINT_A = readMint(process.env.CHILD_SLOT_A ?? '0');
const MINT_B = readMint(process.env.CHILD_SLOT_B ?? '1');

const load = async (mint) => {
  const tc = pda([Buffer.from('token_config'), mint.toBuffer()]);
  const st = await fair.account.tokenConfig.fetch(tc);
  // bind 之前 token_config.pool / position 都还是 default，按 mint 去 DAMM 里现场找。
  // mint 可能排在 token_a（offset 168）也可能排 token_b（offset 200），两边都试。
  let poolKey = st.pool;
  if (poolKey.equals(PublicKey.default)) {
    for (const off of [168, 200]) {
      const accs = await conn.getProgramAccounts(DAMM, { filters: [{ memcmp: { offset: off, bytes: mint.toBase58() } }] });
      if (accs.length) { poolKey = accs[0].pubkey; break; }
    }
    if (!poolKey || poolKey.equals(PublicKey.default)) throw new Error(`找不到 ${mint.toBase58()} 的 DAMM 池`);
  }
  // 还没 bind 时 token_config.position 仍是 default，先按池去 DAMM 里找永久锁 position。
  let position = st.position;
  if (position.equals(PublicKey.default)) {
    const accs = await conn.getProgramAccounts(DAMM, {
      filters: [{ memcmp: { offset: 8, bytes: poolKey.toBase58() } }],
    });
    if (!accs.length) throw new Error(`池 ${poolKey.toBase58()} 下没有 position`);
    position = accs[0].pubkey;
  }
  const pos = cpAmmCoder.accounts.decode('Position', (await conn.getAccountInfo(position)).data);
  const nft = new PublicKey(pos.nft_mint.toString());
  const largest = await conn.getTokenLargestAccounts(nft);
  const nftAcc = largest.value.find((a) => Number(a.amount) > 0)?.address;
  const owner = st.isMother ? CONFIG : tc;                       // position NFT 的持有者
  const pool = await amm.fetchPoolState(poolKey);
  const isA = pool.tokenAMint.equals(mint);
  return {
    mint, tc, tcState: st, poolKey, poolState: pool,
    position, nft, nftAcc, owner, isA,
    progMint: isA ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
    progWsol: isA ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
    pairAta: getAssociatedTokenAddressSync(mint, owner, true, isA ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID),
    wsolAta: getAssociatedTokenAddressSync(WSOL, tc, true, isA ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID),
  };
};

const A = await load(MINT_A);
const B = await load(MINT_B);

console.log('=== 两枚子币的独立身份 ===');
for (const [tag, c] of [['A', A], ['B', B]]) {
  console.log(`  ${tag} mint=${c.mint.toBase58()} tc=${c.tc.toBase58()}`);
  console.log(`     pool=${c.poolKey.toBase58()} position=${c.position.toBase58()}`);
  console.log(`     nft=${c.nft.toBase58()} holder=${c.nftAcc?.toBase58()} owner=${c.owner.toBase58()}`);
}
ok('两个 token_config 不同', !A.tc.equals(B.tc));
ok('两个曲线/DAMM 池不同', !A.poolKey.equals(B.poolKey));
ok('两枚 position 不同', !A.position.equals(B.position));
ok('两枚 position NFT 不同', !A.nft.equals(B.nft));
ok('A 的 NFT 归 A 的 token_config', A.nftAcc != null && A.owner.equals(A.tc), A.owner.toBase58());
ok('B 的 NFT 归 B 的 token_config', B.nftAcc != null && B.owner.equals(B.tc), B.owner.toBase58());
ok('A/B 各自的 WSOL 通道不同', !A.wsolAta.equals(B.wsolAta));
ok('A/B 各自的币侧收款 ATA 不同', !A.pairAta.equals(B.pairAta));

// ── 各自 bind_pool（子币的 NFT 归各自 token_config，这是本轮修的那条）──
console.log('\n[bind] 两枚子币各自绑定自己的 DAMM 池');
for (const [tag, c] of [['A', A], ['B', B]]) {
  if (!c.tcState.pool.equals(PublicKey.default)) { ok(`${tag} 已绑定`, true, c.tcState.pool.toBase58()); continue; }
  await sendOk(await fair.methods.bindPool().accounts({    config: CONFIG, tokenConfig: c.tc, mint: c.mint,
    allowedDamm: pda([Buffer.from('allowed_damm'), DAMM.toBuffer()]), dammProgram: DAMM,
    pool: c.poolKey, position: c.position, positionNft: c.nft,
    vaultA: c.isA ? c.poolState.tokenAVault : c.poolState.tokenBVault,
    vaultB: c.isA ? c.poolState.tokenBVault : c.poolState.tokenAVault,
    tokenAProgram: c.isA ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
    tokenBProgram: c.isA ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
  }).remainingAccounts([
    { pubkey: c.nftAcc, isWritable: false, isSigner: false },
    { pubkey: c.tcState.curvePool, isWritable: false, isSigner: false },
  ]).transaction(), []);
  const after = await fair.account.tokenConfig.fetch(c.tc);
  ok(`${tag} bind 成功且指向自己的池`, after.pool.equals(c.poolKey), after.pool.toBase58());
  ok(`${tag} position/NFT 已落库`, after.position.equals(c.position) && after.positionNft.equals(c.nft));
  c.tcState = after;
}
ok('A/B 绑定到不同的池', !A.tcState.pool.equals(B.tcState.pool));

// ── 串币负面：A 的 token_config 配 B 的账户，一定被拒 ──────────────────
console.log('\n[串币] A 的 TC 拿 B 的账户去领费');
const claimTx = (c, over = {}) => {
  const p = { ...c, ...over };
  return fair.methods.claimPoolFee().accounts({
    config: CONFIG, tokenConfig: p.tc, fairMint: p.mint, wsolMint: WSOL,
    wsolAta: p.wsolAta, pairAta: p.pairAta,
    allowedDamm: pda([Buffer.from('allowed_damm'), DAMM.toBuffer()]), dammProgram: DAMM,
    pool: p.poolKey, poolAuthority: DAMM_AUTH,
    tokenAVault: p.poolState.tokenAVault, tokenBVault: p.poolState.tokenBVault,
    position: p.position, positionNftAccount: p.nftAcc,
    eventAuthority: EVENT_AUTH,
    tokenAProgram: p.progMint, tokenBProgram: p.progWsol,
    associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
    payer: payer.publicKey, systemProgram: SystemProgram.programId,
  }).transaction();
};
{
  const err = await sendExpectFail(await claimTx(A, { poolKey: B.poolKey, position: B.position, nftAcc: B.nftAcc, poolState: B.poolState }));
  const code = codeOf(err);
  ok('拒绝：A 的 TC + B 的池', code === 6025 || code === 6043 || code === 6029, `Custom:${code}(${NUM[code] || '?'})`);
}
{
  const err = await sendExpectFail(await claimTx(A, { wsolAta: B.wsolAta }));
  const code = codeOf(err);
  ok('拒绝：A 的 TC + B 的 WSOL 通道', code === 6029, `Custom:${code}(${NUM[code] || '?'})`);
}
{
  const err = await sendExpectFail(await claimTx(A, { pairAta: B.pairAta }));
  const code = codeOf(err);
  ok('拒绝：A 的 TC + B 的币侧 ATA', code === 6041 || code === 6029, `Custom:${code}(${NUM[code] || '?'})`);
}
{
  const err = await sendExpectFail(await claimTx(A, { nftAcc: B.nftAcc }));
  const code = codeOf(err);
  ok('拒绝：A 的 TC + B 的 position NFT 账户', code !== 0 && code !== -1, `Custom:${code}(${NUM[code] || '?'})`);
}

// ── 各自跑通：造成交 → 领费 → 分账 ─────────────────────────────────────
const ensureAta = async (owner, mint, prog) => {
  const ata = getAssociatedTokenAddressSync(mint, owner, true, prog);
  if (!(await conn.getAccountInfo(ata))) {
    await sendOk(new Transaction().add(createAssociatedTokenAccountIdempotentInstruction(
      payer.publicKey, ata, owner, mint, prog)), []);
  }
  return ata;
};

for (const [tag, c] of [['A', A], ['B', B]]) {
  console.log(`\n[${tag}] 造成交 → 领 0.5% 池费 → 分账 85/10/5`);
  const adminWsol = await ensureAta(payer.publicKey, WSOL, TOKEN_PROGRAM_ID);
  const adminFair = await ensureAta(payer.publicKey, c.mint, TOKEN_2022_PROGRAM_ID);
  const need = 20_000_000_000n;
  const cur = BigInt((await conn.getTokenAccountBalance(adminWsol)).value.amount);
  if (cur < need) {
    await sendOk(new Transaction().add(SystemProgram.transfer({
      fromPubkey: payer.publicKey, toPubkey: adminWsol, lamports: Number(need - cur),
    })), []);
  }
  const swapIn = async (inMint, amt) => {
    const s = await amm.fetchPoolState(c.poolKey);
    const isA = s.tokenAMint.equals(inMint);
    await sendOk(await amm.swap({
      payer: payer.publicKey, pool: c.poolKey, inputTokenMint: inMint,
      outputTokenMint: isA ? s.tokenBMint : s.tokenAMint,
      amountIn: new BN(amt.toString()), minimumAmountOut: new BN(0),
      tokenAMint: s.tokenAMint, tokenBMint: s.tokenBMint,
      tokenAVault: s.tokenAVault, tokenBVault: s.tokenBVault,
      tokenAProgram: c.progMint, tokenBProgram: c.progWsol,
      referralTokenAccount: null,
    }), []);
  };
  for (let i = 0; i < 4; i++) await swapIn(WSOL, 3_000_000_000n);
  const fairBal = BigInt((await conn.getTokenAccountBalance(adminFair)).value.amount);
  if (fairBal > 1_000_000n) await swapIn(c.mint, (fairBal / 3n).toString());
  ok(`${tag} 池内已产生成交`, fairBal > 0n, `${fairBal} 最小单位`);

  const before = await bal(c.tc);
  const beforeBurn = await bal(BURN_VAULT);
  const beforeLiq = await bal(LIQ_VAULT);
  const beforeCreator = await bal(payer.publicKey);
  await sendOk(await claimTx(c));
  const after = await bal(c.tc);
  ok(`${tag} 池费进了自己的 token_config`, after > before, `+${sol(after - before)} SOL`);
  const rentTc = BigInt(await conn.getMinimumBalanceForRentExemption((await conn.getAccountInfo(c.tc)).data.length));
  const src = after - rentTc;
  await sendOk(await fair.methods.splitChildFees().accounts({
    config: CONFIG, tokenConfig: c.tc, burnVault: BURN_VAULT, liqVault: LIQ_VAULT,
    creatorDest: payer.publicKey, exitProgram: null,
  }).transaction(), []);
  const d = {
    burn: (await bal(BURN_VAULT)) - beforeBurn,
    liq: (await bal(LIQ_VAULT)) - beforeLiq,
    creator: (await bal(payer.publicKey)) - beforeCreator,
  };
  console.log(`  ${tag} 分账源 ${sol(src)} → 85% ${sol(d.creator)} / 10% ${sol(d.burn)} / 5% ${sol(d.liq)}`);
  ok(`${tag} 85% 归创建者`, src > 0n && Math.abs(Number(d.creator) / Number(src) - 0.85) < 0.02);
  ok(`${tag} 10% 进销毁金库`, src > 0n && Math.abs(Number(d.burn) / Number(src) - 0.10) < 0.02);
  ok(`${tag} 5% 进加池金库`, src > 0n && Math.abs(Number(d.liq) / Number(src) - 0.05) < 0.02);
  // 分完账之后 TA 只剩租金，B 不能从 A 的账户里拿走任何东西
  ok(`${tag} 分账后自己 TC 只剩租金`, (await bal(c.tc)) < rentTc + 10_000n, sol(await bal(c.tc)));
}

console.log(`\n失败断言 ${fails.length}`);
if (fails.length) { console.log(fails.join('\n')); process.exit(1); }
