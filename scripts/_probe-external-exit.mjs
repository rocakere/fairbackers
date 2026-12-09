// create_child_token 的 External 出口负面：exit_program 指「可执行程序账户」或「本协议自己的 PDA」
// 都必须被 InvalidParameter(6041) 拒，且不留下 token_config / launch_receipt。
import fs from 'fs';
import * as anchorPkg from '@coral-xyz/anchor';
import { Connection, Keypair, PublicKey, SystemProgram, Transaction } from '@solana/web3.js';
import { createMint, TOKEN_2022_PROGRAM_ID } from '@solana/spl-token';
const anchor = anchorPkg.default ?? anchorPkg;

const conn = new Connection(process.env.RPC || 'http://127.0.0.1:8899', 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync(process.env.PAYER_KEY || '/mnt/d/flpwe3/flp-curve-lab/keys/admin.json', 'utf8'))));
const idl = JSON.parse(fs.readFileSync('/mnt/d/fair/program/target/idl/fair_core.json', 'utf8'));
const fairId = new PublicKey(idl.address);
const provider = new anchor.AnchorProvider(conn, new anchor.Wallet(payer), { commitment: 'confirmed' });
const fair = new anchor.Program(idl, provider);
const pda = (seeds, prog = fairId) => PublicKey.findProgramAddressSync(seeds, prog)[0];

const DBC = new PublicKey('dbcij3LWUppWqq96dh6gJWwBifmcGfLSB5D4DuSMaqN');
const CONFIG = pda([Buffer.from('config')]);
const MOTHER_DBC_CONFIG = new PublicKey(process.env.DBC_MOTHER_CONFIG);

const fails = [];
const ok = (n, c, d = '') => { c ? console.log(`PASS  ${n}${d ? ' ' + d : ''}`) : (fails.push(n), console.log(`FAIL  ${n} ${d}`)); };
const sol = (v) => (Number(v) / 1e9).toFixed(6);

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
const fixed = (s, n) => { const o = Buffer.alloc(n); Buffer.from(s).copy(o); return o; };

const allowedCurve = pda([Buffer.from('allowed_curve'), DBC.toBuffer(), MOTHER_DBC_CONFIG.toBuffer()]);
const MK = Keypair.generate();
console.log(`\n[1] create_child_token External 出口负面`);
await createMint(conn, payer, payer.publicKey, null, 6, MK, undefined, TOKEN_2022_PROGRAM_ID);
console.log(`  临时 mint ${MK.publicKey.toBase58()}`);
const balBefore = await conn.getBalance(payer.publicKey);

const build = async (exitProgram, acct) => fair.methods
  .createChildToken(
    { name: fixed('NEG-EXT', 32), symbol: fixed('NEGX', 10), uri: fixed('https://example.invalid/n.json', 200) },
    { external: {} }, exitProgram, new Array(32).fill(0)
  )
  .accounts({
    creator: payer.publicKey, config: CONFIG, childMint: MK.publicKey,
    allowedCurve, dbcProgram: DBC, dbcConfig: MOTHER_DBC_CONFIG,
    dbcPool: new PublicKey(process.env.MOTHER_DBC_POOL),
    tokenConfig: pda([Buffer.from('token_config'), MK.publicKey.toBuffer()]),
    launchReceipt: pda([Buffer.from('launch_receipt'), MK.publicKey.toBuffer()]),
    tokenProgram: TOKEN_2022_PROGRAM_ID, systemProgram: SystemProgram.programId,
  })
  .remainingAccounts([{ pubkey: acct, isWritable: false, isSigner: false }])
  .transaction();

const NUM = { 6010: 'InvalidExitMode', 6041: 'InvalidParameter' };
{
  const code = codeOf(await sendExpectFail(await build(DBC, DBC), [MK]));
  ok('拒绝：exit_program = 可执行程序账户（DBC 程序本身）', code === 6041, `Custom:${code}(${NUM[code] || '?'})`);
}
{
  const code = codeOf(await sendExpectFail(await build(CONFIG, CONFIG), [MK]));
  ok('拒绝：exit_program = 本协议 PDA（config）', code === 6041, `Custom:${code}(${NUM[code] || '?'})`);
}
ok('两笔被拒没留下 token_config', (await conn.getAccountInfo(pda([Buffer.from('token_config'), MK.publicKey.toBuffer()]))) === null);
ok('两笔被拒没留下 launch_receipt', (await conn.getAccountInfo(pda([Buffer.from('launch_receipt'), MK.publicKey.toBuffer()]))) === null);
console.log(`  payer 净出 ${sol(balBefore - (await conn.getBalance(payer.publicKey)))} SOL（临时 mint 房租 + 两笔交易费）`);

console.log(`\n失败断言 ${fails.length}`);
if (fails.length) { console.log(fails.join('\n')); process.exit(1); }
