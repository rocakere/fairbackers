// 验证费用使用腿：burn_buyback（回购销毁）与 add_liquidity_vault（自动加池）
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
const { CpAmm, derivePoolAuthority, cpAmmCoder } = cpAmmPkg;
const posLiq = async () => {
  const info = await conn.getAccountInfo(POSITION);
  return BigInt(cpAmmCoder.accounts.decode('Position', info.data).permanent_locked_liquidity.toString());
};

const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync('/mnt/d/flpwe3/flp-curve-lab/keys/admin.json', 'utf8'))));
const idl = JSON.parse(fs.readFileSync('/mnt/d/fair/program/target/idl/fair_core.json', 'utf8'));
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
    if (st?.confirmationStatus === 'confirmed' || st?.confirmationStatus === 'finalized') return sig;
    await new Promise((r) => setTimeout(r, 1000));
  }
  throw new Error('unconfirmed ' + sig);
};
const fair = new anchor.Program(idl, provider);
const amm = new CpAmm(conn);
const pda = (seeds, prog = fairId) => PublicKey.findProgramAddressSync(seeds, prog)[0];

const DAMM_PROGRAM = new PublicKey('cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const WSOL = new PublicKey('So11111111111111111111111111111111111111112');
const CONFIG = new PublicKey('x9wxnEnEGQvJ6whyivu1nqViNfM7TP1SexjzQuaG4gc');
const TC = new PublicKey('72u1dsZGqdj8fJNzF3NPgJmRMbFVaYR3qiG3rwJkoahZ');
const MOTHER = new PublicKey('5LZZsCvjyxyXEBtECRw5G9KtfQwXUskUWYAmQ9Z17NPd');
const BURN_VAULT = new PublicKey('6rrxkkKsSLsf6eSYm5zKafkADEvDbmEzE7dKHLDfb1td');
const LIQ_VAULT = new PublicKey('B4uCEmmzPmaMm2ChHjEcprPCFE1jwGPsxhxg91EthKFc');
// 池/position/NFT 一律从链上 token_config 现读，不写死地址（重置链后地址会换新）。
const TC_STATE = await fair.account.tokenConfig.fetch(TC);
const POOL = TC_STATE.pool;
const POSITION = TC_STATE.position;
const NFT_MINT = TC_STATE.positionNft;
const DAMM_AUTH = derivePoolAuthority();
const EVENT_AUTH = pda([Buffer.from('__event_authority')], DAMM_PROGRAM);

const fails = [];
const ok = (n, c, d = '') => { c ? console.log(`PASS  ${n}${d ? ' ' + d : ''}`) : (fails.push(n), console.log(`FAIL  ${n} ${d}`)); };
const sol = (v) => (Number(v) / 1e9).toFixed(6);

const st = await amm.fetchPoolState(POOL);
const progA = Number(st.tokenAFlag) === 1 ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID;
const progB = Number(st.tokenBFlag) === 1 ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID;
const pairAta = getAssociatedTokenAddressSync(MOTHER, CONFIG, true, progA);
// WSOL 通道归这枚币自己的 token_config（每币一个），由合约建/关，这里不预建。
const wsolAta = getAssociatedTokenAddressSync(WSOL, TC, true, progB);
// add_liquidity 的通道是 config 名下的（DAMM add_liquidity 只认一个 payer，配对侧 pair_ata/position 都归 config）。
const wsolAtaCfg = getAssociatedTokenAddressSync(WSOL, CONFIG, true, progB);

if (!(await conn.getAccountInfo(pairAta))) {
  await provider.sendAndConfirm(new Transaction().add(
    createAssociatedTokenAccountIdempotentInstruction(payer.publicKey, pairAta, CONFIG, MOTHER, progA),
  ), []);
}
const fund = async (to, lamports) => {
  const cur = BigInt(await conn.getBalance(to));
  if (cur < BigInt(lamports)) {
    await provider.sendAndConfirm(new Transaction().add(SystemProgram.transfer({
      fromPubkey: payer.publicKey, toPubkey: to, lamports: Number(BigInt(lamports) - cur),
    })), []);
  }
};

// ---------- 1. burn_buyback ----------
console.log('\n[1] burn_buyback 回购销毁');
await fund(BURN_VAULT, 6_000_000_000n);
console.log(`  burn_vault 余额 ${sol(await conn.getBalance(BURN_VAULT))} SOL`);
const supBefore = BigInt((await conn.getTokenSupply(MOTHER)).value.amount);
const burnSig = await provider.sendAndConfirm(await fair.methods.burnBuyback(new BN(1)).accounts({
  config: CONFIG, tokenConfig: TC, burnVault: BURN_VAULT,
  motherMint: MOTHER, wsolMint: WSOL, wsolAta, pairAta,
  allowedDamm: pda([Buffer.from('allowed_damm'), DAMM_PROGRAM.toBuffer()]),
  dammProgram: DAMM_PROGRAM, pool: POOL, poolAuthority: DAMM_AUTH,
  tokenAVault: st.tokenAVault, tokenBVault: st.tokenBVault,
  eventAuthority: EVENT_AUTH,
  tokenAProgram: progA, tokenBProgram: progB,
  associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
  payer: payer.publicKey,
  systemProgram: SystemProgram.programId,
}).transaction(), []);
const supAfter = BigInt((await conn.getTokenSupply(MOTHER)).value.amount);
const burned = supBefore - supAfter;
ok('回购销毁真的减少了供应量', burned > 0n, `-${burned} 最小单位（${(Number(burned) / 1e6).toFixed(4)} 枚）`);
console.log(`  burn_vault 余 ${sol(await conn.getBalance(BURN_VAULT))} SOL / sig ${burnSig.slice(0, 12)}…`);

// ---------- 2. add_liquidity_vault ----------
console.log('\n[2] add_liquidity_vault 自动加池');
await fund(LIQ_VAULT, 7_000_000_000n);
console.log(`  liq_vault 余额 ${sol(await conn.getBalance(LIQ_VAULT))} SOL`);
const before = await amm.fetchPoolState(POOL);
const posBefore = await posLiq();
const nftAta = (await conn.getTokenAccountsByOwner(CONFIG, { mint: NFT_MINT })).value[0].pubkey;
const liqSig = await provider.sendAndConfirm(await fair.methods
  .addLiquidityVault(new BN(5_000_000_000), new BN('1000000'), new BN('18446744073709551615'), new BN('18446744073709551615'), new BN(1))
  .accounts({
    config: CONFIG, tokenConfig: TC, liqVault: LIQ_VAULT,
    fairMint: MOTHER, wsolMint: WSOL, wsolAta: wsolAtaCfg, pairAta,
    allowedDamm: pda([Buffer.from('allowed_damm'), DAMM_PROGRAM.toBuffer()]),
    dammProgram: DAMM_PROGRAM, pool: POOL, poolAuthority: DAMM_AUTH,
    tokenAVault: before.tokenAVault, tokenBVault: before.tokenBVault,
    eventAuthority: EVENT_AUTH, position: POSITION,
    positionNftAccount: nftAta, positionNftMint: NFT_MINT,
    payer: payer.publicKey, nftTokenProgram: TOKEN_2022_PROGRAM_ID,
    tokenAProgram: progA, tokenBProgram: progB,
    associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID,
    systemProgram: SystemProgram.programId,
  }).transaction(), []);
const after = await amm.fetchPoolState(POOL);
const posAfter = await posLiq();
ok('position 永久锁流动性增加', posAfter > posBefore, `${posBefore} → ${posAfter}`);
ok('池子 liquidity 增加', after.liquidity > before.liquidity, `${before.liquidity} → ${after.liquidity}`);
console.log(`  liq_vault 余 ${sol(await conn.getBalance(LIQ_VAULT))} SOL / sig ${liqSig.slice(0, 12)}…`);

console.log(`\n失败断言 ${fails.length}`);
process.exit(fails.length ? 1 : 0);
