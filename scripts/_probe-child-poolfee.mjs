// 子币迁移后的 0.5% 池费链路：在子 DAMM 池造真实成交 → claim_pool_fee → split_child_fees 85/10/5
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
provider.sendAndConfirm = async (tx, signers = []) => {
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
const fair = new anchor.Program(idl, provider);
const amm = new CpAmm(conn);
const pda = (seeds, prog = fairId) => PublicKey.findProgramAddressSync(seeds, prog)[0];

const WSOL = new PublicKey('So11111111111111111111111111111111111111112');
const DAMM = new PublicKey('cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const CONFIG = new PublicKey('x9wxnEnEGQvJ6whyivu1nqViNfM7TP1SexjzQuaG4gc');
const CHILD = new PublicKey('A8DtrHWHb9wj2PiXvbuDkAKHv76EeXT3zNi83guLXPQP');
const CHILD_TC = pda([Buffer.from('token_config'), CHILD.toBuffer()]);
const BURN_VAULT = pda([Buffer.from('burn_vault')]);
const LIQ_VAULT = pda([Buffer.from('liq_vault')]);
const DAMM_AUTH = derivePoolAuthority();
const EVENT_AUTH = pda([Buffer.from('__event_authority')], DAMM);

const fails = [];
const ok = (n, c, d = '') => { c ? console.log(`PASS  ${n}${d ? ' ' + d : ''}`) : (fails.push(n), console.log(`FAIL  ${n} ${d}`)); };
const sol = (v) => (Number(v) / 1e9).toFixed(6);
const bal = async (k) => BigInt(await conn.getBalance(k));

const tc = await fair.account.tokenConfig.fetch(CHILD_TC);
console.log(`[0] 子 TC ${CHILD_TC.toBase58()} / pool ${tc.pool.toBase58()} / position ${tc.position.toBase58()}`);
ok('子币已绑定池', !tc.pool.equals(PublicKey.default));

const pool = tc.pool;
let st = await amm.fetchPoolState(pool);
const childIsA = st.tokenAMint.equals(CHILD);
const progA = childIsA ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID;   // 子币 mint 的程序
const progB = childIsA ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID;   // WSOL 的程序
console.log(`  池 tokenA=${st.tokenAMint.toBase58().slice(0, 8)} tokenB=${st.tokenBMint.toBase58().slice(0, 8)}`);

// 子币 position NFT 的持币账户（归子 TC）
const posInfo = await conn.getAccountInfo(tc.position);
const pos = cpAmmCoder.accounts.decode('Position', posInfo.data);
const nftMint = new PublicKey(pos.nft_mint.toString());
const largest = await conn.getTokenLargestAccounts(nftMint);
const nftAcc = largest.value.find((a) => Number(a.amount) > 0)?.address;
console.log(`  position NFT ${nftMint.toBase58()} 持币账户 ${nftAcc?.toBase58()}`);
ok('找到 position NFT 持币账户', !!nftAcc);

// ── [1] 在子池造真实成交，产生 0.5% 池费 ─────────────────────────
console.log('\n[1] 在子 DAMM 池造成交');
const ensureAta = async (owner, mint, prog) => {
  const ata = getAssociatedTokenAddressSync(mint, owner, true, prog);
  if (!(await conn.getAccountInfo(ata))) {
    await provider.sendAndConfirm(new Transaction().add(createAssociatedTokenAccountIdempotentInstruction(
      payer.publicKey, ata, owner, mint, prog)), []);
  }
  return ata;
};
const adminWsol = await ensureAta(payer.publicKey, WSOL, TOKEN_PROGRAM_ID);
const adminChild = await ensureAta(payer.publicKey, CHILD, TOKEN_2022_PROGRAM_ID);
const need = 20_000_000_000n;
const curW = BigInt((await conn.getTokenAccountBalance(adminWsol)).value.amount);
if (curW < need) {
  await provider.sendAndConfirm(new Transaction().add(SystemProgram.transfer({
    fromPubkey: payer.publicKey, toPubkey: adminWsol, lamports: Number(need - curW),
  })), []);
}
const swapIn = async (inMint, amt) => {
  const s = await amm.fetchPoolState(pool);
  const a = s.tokenAMint.equals(inMint);
  await provider.sendAndConfirm(await amm.swap({
    payer: payer.publicKey, pool, inputTokenMint: inMint,
    outputTokenMint: a ? s.tokenBMint : s.tokenAMint,
    amountIn: new BN(amt.toString()), minimumAmountOut: new BN(0),
    tokenAMint: s.tokenAMint, tokenBMint: s.tokenBMint,
    tokenAVault: s.tokenAVault, tokenBVault: s.tokenBVault,
    tokenAProgram: progA, tokenBProgram: progB,
    referralTokenAccount: null,
  }), []);
};
for (let i = 0; i < 4; i++) await swapIn(WSOL, 3_000_000_000n);
const childBal = BigInt((await conn.getTokenAccountBalance(adminChild)).value.amount);
if (childBal > 1_000_000n) await swapIn(CHILD, (childBal / 3n).toString());
console.log('  已成交 5 笔');
ok('子币 ATA 收到币（成交生效）', childBal > 0n, `${childBal} 最小单位`);

// ── [2] claim_pool_fee（子币口径：wsol 通道归子 TC，pair_ata 归 config）──
console.log('\n[2] 领子币 0.5% 池费');
st = await amm.fetchPoolState(pool);
const before = await bal(CHILD_TC);
// 币侧收款 ATA 归「position NFT 的持有者」：子币就是它自己的 token_config（母币才是 config）。
const pairAta = await ensureAta(CHILD_TC, CHILD, TOKEN_2022_PROGRAM_ID);
const tcWsol = getAssociatedTokenAddressSync(WSOL, CHILD_TC, true, TOKEN_PROGRAM_ID);
await provider.sendAndConfirm(await fair.methods.claimPoolFee().accounts({
  config: CONFIG, tokenConfig: CHILD_TC, fairMint: CHILD, wsolMint: WSOL,
  wsolAta: tcWsol, pairAta,
  allowedDamm: pda([Buffer.from('allowed_damm'), DAMM.toBuffer()]), dammProgram: DAMM,
  pool, poolAuthority: DAMM_AUTH,
  tokenAVault: st.tokenAVault, tokenBVault: st.tokenBVault,
  position: tc.position, positionNftAccount: nftAcc,
  eventAuthority: EVENT_AUTH,
  tokenAProgram: progA, tokenBProgram: progB,
  associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
  payer: payer.publicKey, systemProgram: SystemProgram.programId,
}).transaction(), []);
const after = await bal(CHILD_TC);
ok('子币池费已归集进子 TC', after > before, `+${sol(after - before)} SOL`);
ok('领取后子币 TC 仍保有租金（没被清空）', after > 1_000_000n, sol(after));

// ── [3] split_child_fees 85/10/5 ─────────────────────────────
console.log('\n[3] 子币分账 85 / 10 / 5');
const tcState = await fair.account.tokenConfig.fetch(CHILD_TC);
console.log(`  exitMode=${JSON.stringify(tcState.exitMode)} creator=${tcState.creator.toBase58()}`);
const s0 = { burn: await bal(BURN_VAULT), liq: await bal(LIQ_VAULT), creator: await bal(tcState.creator) };
const rentTc = BigInt(await conn.getMinimumBalanceForRentExemption((await conn.getAccountInfo(CHILD_TC)).data.length));
const src = (await bal(CHILD_TC)) - rentTc;
await provider.sendAndConfirm(await fair.methods.splitChildFees().accounts({
  config: CONFIG, tokenConfig: CHILD_TC, burnVault: BURN_VAULT, liqVault: LIQ_VAULT,
  creatorDest: tcState.creator,
  exitProgram: tcState.exitProgram.equals(PublicKey.default) ? null : tcState.exitProgram,
}).transaction(), []);
const s1 = { burn: await bal(BURN_VAULT), liq: await bal(LIQ_VAULT), creator: await bal(tcState.creator) };
const d = { burn: s1.burn - s0.burn, liq: s1.liq - s0.liq, creator: s1.creator - s0.creator };
console.log(`  分账源 ${sol(src)} → 出口 ${sol(d.creator)} / burn ${sol(d.burn)} / liq ${sol(d.liq)}`);
ok('85% 归创建者', src > 0n && Math.abs(Number(d.creator) / Number(src) - 0.85) < 0.02, `${(Number(d.creator) / Number(src) * 100).toFixed(2)}%`);
ok('10% 进销毁金库', src > 0n && Math.abs(Number(d.burn) / Number(src) - 0.10) < 0.02, `${(Number(d.burn) / Number(src) * 100).toFixed(2)}%`);
ok('5% 进加池金库', src > 0n && Math.abs(Number(d.liq) / Number(src) - 0.05) < 0.02, `${(Number(d.liq) / Number(src) * 100).toFixed(2)}%`);

console.log(`\n失败断言 ${fails.length}`);
if (fails.length) { console.log(fails.join('\n')); process.exit(1); }
