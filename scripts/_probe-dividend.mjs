// 分红全链路探针：往 dividend_vault 打钱 → 开轮（只记账）→ 领取（金库直接付）→ 关轮
// 单叶树（1 个 claimant、proof = 空数组）。
import fs from 'fs';
import BN from 'bn.js';
import * as anchorPkg from '@coral-xyz/anchor';
import { Connection, Keypair, PublicKey, SystemProgram, Transaction } from '@solana/web3.js';
import { keccak_256 } from '@noble/hashes/sha3';

const anchor = anchorPkg.default ?? anchorPkg;
const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync('/mnt/d/flpwe3/flp-curve-lab/keys/admin.json', 'utf8'))));
const idl = JSON.parse(fs.readFileSync('/mnt/d/fair/program/target/idl/fair_core.json', 'utf8'));
const divKp = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync('/home/rocakere/.fair-keys-v1-local/div.json', 'utf8'))));
const fairId = new PublicKey(idl.address);
const provider = new anchor.AnchorProvider(conn, new anchor.Wallet(payer), { commitment: 'confirmed' });
const send = async (tx, signers = []) => {
  if (!tx.recentBlockhash) tx.recentBlockhash = (await conn.getLatestBlockhash()).blockhash;
  tx.feePayer = payer.publicKey;
  tx.partialSign(payer, ...signers);
  const sig = await conn.sendRawTransaction(tx.serialize(), { skipPreflight: false, maxRetries: 5 });
  for (let i = 0; i < 90; i++) {
    const st = (await conn.getSignatureStatuses([sig])).value[0];
    if (st?.err) throw new Error('tx err ' + JSON.stringify(st.err) + ' ' + sig);
    if (st?.confirmationStatus === 'confirmed' || st?.confirmationStatus === 'finalized') return sig;
    await new Promise((r) => setTimeout(r, 1000));
  }
  throw new Error('unconfirmed ' + sig);
};
provider.sendAndConfirm = send;
const fair = new anchor.Program(idl, provider);
const pda = (seeds) => PublicKey.findProgramAddressSync(seeds, fairId)[0];
const logsOf = async (e) => (e.logs ?? (e.getLogs ? await e.getLogs(conn) : [])) || [];

const CONFIG = new PublicKey('x9wxnEnEGQvJ6whyivu1nqViNfM7TP1SexjzQuaG4gc');
const DIV_VAULT = pda([Buffer.from('dividend_vault')]);
const fails = [];
const ok = (n, c, d = '') => { c ? console.log(`PASS  ${n}${d ? ' ' + d : ''}`) : (fails.push(n), console.log(`FAIL  ${n} ${d}`)); };
const sol = (v) => (Number(v) / 1e9).toFixed(6);
const leaf = (claimant, amount) => {
  const buf = Buffer.alloc(41);
  buf[0] = 0;
  claimant.toBuffer().copy(buf, 1);
  buf.writeBigUInt64LE(BigInt(amount.toString()), 33);
  return Buffer.from(keccak_256(buf));
};

// 1) 分红签发钥要有租金（round 的 init payer 是它）
if ((await conn.getBalance(divKp.publicKey)) < 50_000_000) {
  await send(new Transaction().add(SystemProgram.transfer({
    fromPubkey: payer.publicKey, toPubkey: divKp.publicKey, lamports: 100_000_000,
  })), []);
}
// 1b) 往分红金库打 21 SOL。开轮有 20 SOL 下限（沿用版本0），1 SOL 那种小额会被 BelowThreshold 拒。
await send(new Transaction().add(SystemProgram.transfer({
  fromPubkey: payer.publicKey, toPubkey: DIV_VAULT, lamports: 21_000_000_000,
})), []);
const vBefore = await conn.getBalance(DIV_VAULT);
console.log(`\n[0] dividend_vault 余额 ${sol(vBefore)} SOL`);

// 2) 开轮：单叶树，整笔 21 SOL 分给 payer 自己（高于 20 SOL 下限、低于 200 SOL 上限）
const roundId = BigInt(Date.now() % 1_000_000);
const amount = 21_000_000_000n;
const root = Array.from(leaf(payer.publicKey, amount));
const slot = BigInt(await conn.getSlot());
const roundPk = pda([Buffer.from('dividend_round'), Buffer.from(new BN(roundId.toString()).toArray('le', 8))]);
try {
  await send(await fair.methods
    .createDividendRound(new BN(roundId.toString()), root, new BN(amount.toString()), new BN(slot.toString()))
    .accounts({
      dividendAuthority: divKp.publicKey, config: CONFIG, dividendVault: DIV_VAULT,
      round: roundPk, systemProgram: SystemProgram.programId,
    }).transaction(), [divKp]);
  const acc = await conn.getAccountInfo(roundPk);
  const vAfter = await conn.getBalance(DIV_VAULT);
  ok('开轮：round 建好、金库余额不动（钱留在金库待领）',
    !!acc && acc.data.length > 8 && vAfter === vBefore,
    `len=${acc ? acc.data.length : 0}, vault ${sol(vBefore)} → ${sol(vAfter)}`);
} catch (e) {
  console.log('  开轮失败:', String(e.message).split('\n')[0].slice(0, 90), '|', (await logsOf(e)).slice(-4).join(' // '));
  ok('开轮：round 建好、金库余额不动（钱留在金库待领）', false, '见上');
}

// 3) 领取：金库 → claimant
const before = await conn.getBalance(payer.publicKey);
const vBeforeClaim = await conn.getBalance(DIV_VAULT);
try {
  await send(await fair.methods
    .claimDividend(new BN(roundId.toString()), new BN(amount.toString()), [])
    .accounts({
      claimant: payer.publicKey,
      config: CONFIG,
      round: roundPk,
      claimRecord: pda([Buffer.from('dividend_claim'), Buffer.from(new BN(roundId.toString()).toArray('le', 8)), payer.publicKey.toBuffer()]),
      dividendVault: DIV_VAULT,
      systemProgram: SystemProgram.programId,
    }).transaction(), []);
  const after = await conn.getBalance(payer.publicKey);
  const vAfterClaim = await conn.getBalance(DIV_VAULT);
  ok('领取：金库 → claimant，两账户互抵',
    (vBeforeClaim - vAfterClaim) === Number(amount) && (after - before) > 0,
    `vault ${sol(vBeforeClaim)} → ${sol(vAfterClaim)}，payer 净 ${sol(after - before)}（含费）`);
} catch (e) {
  console.log('  领取失败:', String(e.message).split('\n')[0].slice(0, 90), '|', (await logsOf(e)).slice(-4).join(' // '));
  ok('领取：金库 → claimant', false, '见上');
}

// 4) 关轮
try {
  await send(await fair.methods.closeRound(new BN(roundId.toString()))
    .accounts({
      dividendAuthority: divKp.publicKey, config: CONFIG, dividendVault: DIV_VAULT, round: roundPk,
    }).transaction(), [divKp]);
  ok('关轮：走通', true);
} catch (e) {
  console.log('  关轮失败:', String(e.message).split('\n')[0].slice(0, 90), '|', (await logsOf(e)).slice(-4).join(' // '));
  ok('关轮：走通', false, '见上');
}

console.log(`\n失败断言 ${fails.length}`);
process.exit(fails.length ? 1 : 0);
