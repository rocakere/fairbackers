// 顾问场景负面断言：全部应当被链上拒掉（本地链实跑）。
// 每个用例都故意只坏一处，其余账户按真实状态拼，避免"因为别的检查先挂"而误判通过。
import fs from 'fs';
import BN from 'bn.js';
import * as anchorPkg from '@coral-xyz/anchor';
import { Connection, Keypair, PublicKey, SystemProgram, Transaction } from '@solana/web3.js';
import {
  getAssociatedTokenAddressSync, createAssociatedTokenAccountIdempotentInstruction,
  TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID, ASSOCIATED_TOKEN_PROGRAM_ID,
} from '@solana/spl-token';
import cpAmmPkg from '@meteora-ag/cp-amm-sdk';
import { keccak_256 } from '@noble/hashes/sha3';

const anchor = anchorPkg.default ?? anchorPkg;
const { CpAmm, derivePoolAuthority, cpAmmCoder } = cpAmmPkg;

const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync('/mnt/d/flpwe3/flp-curve-lab/keys/admin.json', 'utf8'))));
const idl = JSON.parse(fs.readFileSync('/mnt/d/fair/program/target/idl/fair_core.json', 'utf8'));
const fairId = new PublicKey(idl.address);
const provider = new anchor.AnchorProvider(conn, new anchor.Wallet(payer), { commitment: 'confirmed' });

const rawSend = async (tx, signers = []) => {
  if (!tx.recentBlockhash) tx.recentBlockhash = (await conn.getLatestBlockhash()).blockhash;
  tx.feePayer = payer.publicKey;
  tx.partialSign(payer, ...signers);
  const sig = await conn.sendRawTransaction(tx.serialize(), { skipPreflight: true, maxRetries: 5 });
  for (let i = 0; i < 120; i++) {
    const st = (await conn.getSignatureStatuses([sig])).value[0];
    if (st?.err) throw new Error('tx err ' + JSON.stringify(st.err) + ' ' + sig);
    if (st?.confirmationStatus) return sig;
    await new Promise((r) => setTimeout(r, 800));
  }
  throw new Error('unconfirmed ' + sig);
};
provider.sendAndConfirm = rawSend;
const fair = new anchor.Program(idl, provider);
const amm = new CpAmm(conn);
const pda = (seeds, prog = fairId) => PublicKey.findProgramAddressSync(seeds, prog)[0];

const DAMM_PROGRAM = new PublicKey('cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const WSOL = new PublicKey('So11111111111111111111111111111111111111112');
const CONFIG = new PublicKey('x9wxnEnEGQvJ6whyivu1nqViNfM7TP1SexjzQuaG4gc');
const MOTHER = new PublicKey('5LZZsCvjyxyXEBtECRw5G9KtfQwXUskUWYAmQ9Z17NPd');
const TC = pda([Buffer.from('token_config'), MOTHER.toBuffer()]);
const CHILD = new PublicKey('A8DtrHWHb9wj2PiXvbuDkAKHv76EeXT3zNi83guLXPQP');
const BURN_VAULT = pda([Buffer.from('burn_vault')]);
const LIQ_VAULT = pda([Buffer.from('liq_vault')]);
const DIV_VAULT = pda([Buffer.from('dividend_vault')]);
const DAMM_AUTH = derivePoolAuthority();
const EVENT_AUTH = pda([Buffer.from('__event_authority')], DAMM_PROGRAM);
const allowedDamm = (p) => pda([Buffer.from('allowed_damm'), p.toBuffer()]);

const fails = [];
const ok = (n, c, d = '') => { c ? console.log(`PASS  ${n}${d ? ' — ' + d : ''}`) : (fails.push(n), console.log(`FAIL  ${n} ${d}`)); };

// 链上自定义错误码 → 名字（IDL 从 6000 起算）
const NUM = {
  6002: 'Paused', 6026: 'PoolAlreadyBound', 6028: 'BelowThreshold',
  6029: 'VaultMismatch', 6034: 'RoundClosed', 6036: 'AlreadyClaimed',
  6018: 'CurveShapeMismatch', 6037: 'InvalidProof', 6041: 'InvalidParameter', 6043: 'InvalidPosition',
};
const codeOf = (e) => {
  const m = String(e.message ?? '').match(/"Custom":(\d+)/);
  if (m) return { num: Number(m[1]), name: NUM[Number(m[1])] ?? '?custom=' + m[1] };
  return { num: null, name: '?' };
};
const doExpect = async (label, build, names, opts = {}) => {
  try {
    await build();
    ok(`拒绝：${label}`, false, '竟然成功');
  } catch (e) {
    const { num, name } = codeOf(e);
    const hit = names.includes(name) || (opts.allowZero && num === 0);
    ok(`拒绝：${label}`, hit, `${name}${num != null ? '(' + num + ')' : ''}`);
  }
};
const sol = (v) => (Number(v) / 1e9).toFixed(6);
const fund = async (to, lamports) => {
  const cur = BigInt(await conn.getBalance(to));
  if (cur < BigInt(lamports)) {
    await rawSend(new Transaction().add(SystemProgram.transfer({
      fromPubkey: payer.publicKey, toPubkey: to, lamports: Number(BigInt(lamports) - cur),
    })), []);
  }
};
const findTokenAcc = async (owner, mint) => {
  for (const prog of [TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID]) {
    const r = await conn.getTokenAccountsByOwner(owner, { mint, programId: prog });
    if (r.value[0]) return r.value[0].pubkey;
  }
  return null;
};

const tcMother = await fair.account.tokenConfig.fetch(TC);
const stMother = await amm.fetchPoolState(tcMother.pool);
const motherAIsMint = stMother.tokenAMint.equals(MOTHER);
const pairAtaMother = getAssociatedTokenAddressSync(MOTHER, CONFIG, true,
  motherAIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID);
if (!(await conn.getAccountInfo(pairAtaMother))) {
  await rawSend(new Transaction().add(createAssociatedTokenAccountIdempotentInstruction(
    payer.publicKey, pairAtaMother, CONFIG, MOTHER, TOKEN_2022_PROGRAM_ID)), []);
}
const nftAccMother = await findTokenAcc(CONFIG, tcMother.positionNft);
const wsolAtaTcMother = getAssociatedTokenAddressSync(WSOL, TC, true,
  motherAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID);
const wsolAtaCfgMother = getAssociatedTokenAddressSync(WSOL, CONFIG, true,
  motherAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID);

console.log(`[准备] 母池 ${tcMother.pool.toBase58()} / position NFT 账户 ${nftAccMother?.toBase58()}`);
console.log(`[准备] 母 TC ${sol(await conn.getBalance(TC))} / 分红金库 ${sol(await conn.getBalance(DIV_VAULT))} SOL`);

// ── 1. bind_pool 负面（子币还没绑定）────────────────────────────────────────
console.log('\n[1] bind_pool');
const childPoolAccs = await conn.getProgramAccounts(DAMM_PROGRAM, {
  filters: [{ memcmp: { offset: 168, bytes: CHILD.toBase58() } }],
});
const childPoolKey = childPoolAccs[0]?.pubkey;
const stChild = childPoolKey ? await amm.fetchPoolState(childPoolKey) : null;
const childAIsMint = stChild ? stChild.tokenAMint.equals(CHILD) : true;
const childPosAccs = childPoolKey ? await conn.getProgramAccounts(DAMM_PROGRAM, {
  filters: [{ memcmp: { offset: 8, bytes: childPoolKey.toBase58() } }],
}) : [];
const childPosKey = childPosAccs[0]?.pubkey;
let childNft = null, childPosNftAcc = null;
if (childPosKey) {
  const info = await conn.getAccountInfo(childPosKey);
  const pos = cpAmmCoder.accounts.decode('Position', info.data);
  childNft = new PublicKey(pos.nft_mint.toString());
  // 子币的 position NFT 归子币自己的 token_config（母币才归 config）
  childPosNftAcc = await findTokenAcc(pda([Buffer.from('token_config'), CHILD.toBuffer()]), childNft);
}
console.log(`[准备] 子池 ${childPoolKey?.toBase58()} / position ${childPosKey?.toBase58()} / NFT ${childNft?.toBase58()}`);

if (childPoolKey && childPosKey && childNft && childPosNftAcc && stChild) {
  const bindBase = {
    config: CONFIG, tokenConfig: pda([Buffer.from('token_config'), CHILD.toBuffer()]), mint: CHILD,
    allowedDamm: allowedDamm(DAMM_PROGRAM), dammProgram: DAMM_PROGRAM,
    pool: childPoolKey, position: childPosKey, positionNft: childNft,
    vaultA: childAIsMint ? stChild.tokenAVault : stChild.tokenBVault,
    vaultB: childAIsMint ? stChild.tokenBVault : stChild.tokenAVault,
    tokenAProgram: childAIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
    tokenBProgram: childAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
  };
  await doExpect('bind 传假 vault', async () => rawSend(await fair.methods.bindPool().accounts({
    ...bindBase, vaultA: Keypair.generate().publicKey,
  }).remainingAccounts([{ pubkey: childPosNftAcc, isWritable: false, isSigner: false }]).transaction(), []),
  ['VaultMismatch', 'CurveShapeMismatch']);

  const zeroAcc = getAssociatedTokenAddressSync(childNft, payer.publicKey, false, TOKEN_2022_PROGRAM_ID);
  if (!(await conn.getAccountInfo(zeroAcc))) {
    await rawSend(new Transaction().add(createAssociatedTokenAccountIdempotentInstruction(
      payer.publicKey, zeroAcc, payer.publicKey, childNft, TOKEN_2022_PROGRAM_ID)), []);
  }
  await doExpect('bind 传空仓（amount=0、owner 不是 config）', async () => rawSend(await fair.methods.bindPool().accounts({
    ...bindBase,
  }).remainingAccounts([{ pubkey: zeroAcc, isWritable: false, isSigner: false }]).transaction(), []),
  ['InvalidPosition']);

  await doExpect('bind 拿别人的池（母池配子 TC）', async () => rawSend(await fair.methods.bindPool().accounts({
    ...bindBase, pool: tcMother.pool, position: tcMother.position, positionNft: tcMother.positionNft,
    vaultA: motherAIsMint ? stMother.tokenAVault : stMother.tokenBVault,
    vaultB: motherAIsMint ? stMother.tokenBVault : stMother.tokenAVault,
    tokenAProgram: motherAIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
    tokenBProgram: motherAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
  }).remainingAccounts([{ pubkey: pairAtaMother, isWritable: false, isSigner: false }]).transaction(), []),
  ['InvalidParameter', 'CurveShapeMismatch', 'InvalidPosition']);

  await doExpect('bind 已绑定的母币重绑', async () => rawSend(await fair.methods.bindPool().accounts({
    config: CONFIG, tokenConfig: TC, mint: MOTHER,
    allowedDamm: allowedDamm(DAMM_PROGRAM), dammProgram: DAMM_PROGRAM,
    pool: tcMother.pool, position: tcMother.position, positionNft: tcMother.positionNft,
    vaultA: motherAIsMint ? stMother.tokenAVault : stMother.tokenBVault,
    vaultB: motherAIsMint ? stMother.tokenBVault : stMother.tokenAVault,
    tokenAProgram: motherAIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
    tokenBProgram: motherAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
  }).remainingAccounts([{ pubkey: nftAccMother, isWritable: false, isSigner: false }]).transaction(), []),
  ['PoolAlreadyBound']);
} else {
  ok('拒绝：bind 三连（前置状态缺失）', false, '子币 position/NFT 没找到');
}

// ── 2. claim_pool_fee：假 wsol 通道 ─────────────────────────────────────────
console.log('\n[2] claim_pool_fee');
const wsolAtaFake = getAssociatedTokenAddressSync(WSOL, payer.publicKey, true, TOKEN_PROGRAM_ID);
const tcBefore = await conn.getBalance(TC);
const claimBase = {
  config: CONFIG, tokenConfig: TC, fairMint: MOTHER, wsolMint: WSOL,
  pairAta: pairAtaMother,
  allowedDamm: allowedDamm(DAMM_PROGRAM), dammProgram: DAMM_PROGRAM,
  pool: tcMother.pool, poolAuthority: DAMM_AUTH,
  tokenAVault: stMother.tokenAVault, tokenBVault: stMother.tokenBVault,
  position: tcMother.position, positionNftAccount: nftAccMother,
  eventAuthority: EVENT_AUTH,
  tokenAProgram: motherAIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
  tokenBProgram: motherAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
  associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
  systemProgram: SystemProgram.programId, payer: payer.publicKey,
};
await doExpect('claim 塞一个不是本币的 wsol_ata', async () => rawSend(await fair.methods.claimPoolFee()
  .accounts({ ...claimBase, wsolAta: wsolAtaFake }).transaction(), []), ['VaultMismatch']);
ok('假通道那笔没动到 token_config 余额', (await conn.getBalance(TC)) === tcBefore, `${tcBefore}`);

// ── 3. add_liquidity：5 SOL 台阶不能破 ─────────────────────────────────────
console.log('\n[3] add_liquidity_vault');
await fund(LIQ_VAULT, 7_000_000_000n);
const addBase = {
  config: CONFIG, tokenConfig: TC, liqVault: LIQ_VAULT,
  fairMint: MOTHER, wsolMint: WSOL, wsolAta: wsolAtaCfgMother, pairAta: pairAtaMother,
  allowedDamm: allowedDamm(DAMM_PROGRAM), dammProgram: DAMM_PROGRAM,
  pool: tcMother.pool, poolAuthority: DAMM_AUTH,
  tokenAVault: stMother.tokenAVault, tokenBVault: stMother.tokenBVault,
  eventAuthority: EVENT_AUTH, position: tcMother.position,
  positionNftAccount: nftAccMother, positionNftMint: tcMother.positionNft,
  payer: payer.publicKey, nftTokenProgram: TOKEN_2022_PROGRAM_ID,
  tokenAProgram: motherAIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
  tokenBProgram: motherAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
  associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
  systemProgram: SystemProgram.programId,
};
await doExpect('add 传 5 SOL + 1 lamport', async () => rawSend(await fair.methods
  .addLiquidityVault(new BN('5000000001'), new BN('1000000'), new BN('18446744073709551615'), new BN('18446744073709551615'), new BN(1))
  .accounts(addBase).transaction(), []), ['InvalidParameter']);
await doExpect('add 传错的 position', async () => rawSend(await fair.methods
  .addLiquidityVault(new BN('5000000000'), new BN('1000000'), new BN('18446744073709551615'), new BN('18446744073709551615'), new BN(1))
  .accounts({ ...addBase, position: Keypair.generate().publicKey }).transaction(), []),
['InvalidPosition']);

// ── 4. burn：低于 5 SOL 门槛 ────────────────────────────────────────────────
console.log('\n[4] burn_buyback');
await fund(BURN_VAULT, 3_000_000_000n);
const burnBase = {
  config: CONFIG, tokenConfig: TC, burnVault: BURN_VAULT,
  motherMint: MOTHER, wsolMint: WSOL, wsolAta: wsolAtaTcMother, pairAta: pairAtaMother,
  allowedDamm: allowedDamm(DAMM_PROGRAM), dammProgram: DAMM_PROGRAM,
  pool: tcMother.pool, poolAuthority: DAMM_AUTH,
  tokenAVault: stMother.tokenAVault, tokenBVault: stMother.tokenBVault,
  eventAuthority: EVENT_AUTH,
  tokenAProgram: motherAIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
  tokenBProgram: motherAIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
  associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
  systemProgram: SystemProgram.programId, payer: payer.publicKey,
};
await doExpect('burn 金库只有 3 SOL', async () => rawSend(await fair.methods.burnBuyback(new BN(1))
  .accounts(burnBase).transaction(), []), ['BelowThreshold']);

// ── 5. 分账：假金库地址 ────────────────────────────────────────────────────
console.log('\n[5] split_mother_fees');
await doExpect('split_mother 传假 burn_vault', async () => rawSend(await fair.methods.splitMotherFees().accounts({
  config: CONFIG, tokenConfig: TC, burnVault: Keypair.generate().publicKey,
  dividendVault: DIV_VAULT, liqVault: LIQ_VAULT, opsVault: pda([Buffer.from('ops_vault')]),
}).transaction(), []), ['VaultMismatch', '?custom=2010', '?custom=2006']);

// ── 6. paused 全局覆盖 ─────────────────────────────────────────────────────
console.log('\n[6] paused');
await rawSend(await fair.methods.setPaused(true).accounts({ admin: payer.publicKey, config: CONFIG }).transaction(), []);
await doExpect('paused 时 burn 被拒', async () => rawSend(await fair.methods.burnBuyback(new BN(1))
  .accounts(burnBase).transaction(), []), ['Paused']);
await doExpect('paused 时 claim_pool_fee 被拒', async () => rawSend(await fair.methods.claimPoolFee()
  .accounts({ ...claimBase, wsolAta: wsolAtaTcMother }).transaction(), []), ['Paused']);
await rawSend(await fair.methods.setPaused(false).accounts({ admin: payer.publicKey, config: CONFIG }).transaction(), []);
console.log('  已 unpause 恢复');

// ── 7. 分红轮：错证明 / 重复领 / 关轮后再领 / 重复关轮 ────────────────────────
console.log('\n[7] 分红');
const divKp = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync('/home/rocakere/.fair-keys-v1-local/div.json', 'utf8'))));
const leafOf = (claimant, amount) => {
  const buf = Buffer.alloc(41);
  buf[0] = 0;
  claimant.toBuffer().copy(buf, 1);
  buf.writeBigUInt64LE(BigInt(amount.toString()), 33);
  return Buffer.from(keccak_256(buf));
};
await fund(divKp.publicKey, 100_000_000n);
const roundAmount = 20_500_000_000n;
await fund(DIV_VAULT, roundAmount);
const roundId = BigInt(Date.now() % 1_000_000);
const roundPk = pda([Buffer.from('dividend_round'), Buffer.from(new BN(roundId.toString()).toArray('le', 8))]);
const claimRec = (who) => pda([Buffer.from('dividend_claim'), Buffer.from(new BN(roundId.toString()).toArray('le', 8)), who.toBuffer()]);
const leafBuf = leafOf(divKp.publicKey, roundAmount);
await rawSend(await fair.methods.createDividendRound(new BN(roundId.toString()), Array.from(leafBuf),
  new BN(roundAmount.toString()), new BN((await conn.getSlot()).toString()))
  .accounts({ dividendAuthority: divKp.publicKey, config: CONFIG, dividendVault: DIV_VAULT, round: roundPk, systemProgram: SystemProgram.programId })
  .transaction(), [divKp]);
console.log(`  开轮 OK：${sol(roundAmount)} SOL，round_id=${roundId}`);

const claimDix = (who, amount, proof) => fair.methods
  .claimDividend(new BN(roundId.toString()), new BN(amount.toString()), proof)
  .accounts({ claimant: who, config: CONFIG, round: roundPk, claimRecord: claimRec(who), dividendVault: DIV_VAULT, systemProgram: SystemProgram.programId })
  .transaction();

await doExpect('错 proof 领不了', async () => rawSend(await claimDix(divKp.publicKey, roundAmount, [Array.from(keccak_256(Buffer.from('nope')))]), [divKp]),
  ['InvalidProof']);

await rawSend(await claimDix(divKp.publicKey, roundAmount, []), [divKp]);
ok('正确 proof 领到', true, `div 余额 ${sol(await conn.getBalance(divKp.publicKey))}`);

await doExpect('同一轮领第二次', async () => rawSend(await claimDix(divKp.publicKey, roundAmount, []), [divKp]),
  ['AlreadyClaimed'], { allowZero: true });

await rawSend(await fair.methods.closeRound(new BN(roundId.toString()))
  .accounts({ dividendAuthority: divKp.publicKey, config: CONFIG, dividendVault: DIV_VAULT, round: roundPk })
  .transaction(), [divKp]);
console.log('  关轮 OK');

await doExpect('关轮后再领', async () => rawSend(await claimDix(payer.publicKey, roundAmount, [Array.from(keccak_256(Buffer.from('x')))]), []),
  ['RoundClosed']);

await doExpect('同一轮关第二次', async () => rawSend(await fair.methods.closeRound(new BN(roundId.toString()))
  .accounts({ dividendAuthority: divKp.publicKey, config: CONFIG, dividendVault: DIV_VAULT, round: roundPk })
  .transaction(), [divKp]), ['RoundClosed']);

console.log(`\n失败断言 ${fails.length}`);
process.exit(fails.length ? 1 : 0);
