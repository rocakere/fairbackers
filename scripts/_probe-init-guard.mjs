// 反例：非升级权限持有人冒充 admin 调 initialize_config，必须被拒。
import fs from 'fs';
import * as anchorPkg from '@coral-xyz/anchor';
import { Connection, Keypair, PublicKey, SystemProgram, Transaction } from '@solana/web3.js';

const anchor = anchorPkg.default ?? anchorPkg;
const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const idl = JSON.parse(fs.readFileSync('/mnt/d/fair/program/target/idl/fair_core.json', 'utf8'));
const fairId = new PublicKey(idl.address);
const evil = Keypair.generate();
const pda = (s) => PublicKey.findProgramAddressSync(s, fairId);

await conn.confirmTransaction(await conn.requestAirdrop(evil.publicKey, 3_000_000_000), 'confirmed');
const provider = new anchor.AnchorProvider(conn, new anchor.Wallet(evil), { commitment: 'confirmed' });
const fair = new anchor.Program(idl, provider);

const cfg = pda([Buffer.from('config')])[0];
const tx = await fair.methods.initializeConfig({
  devBeneficiary: evil.publicKey, opsOwner: evil.publicKey, dividendAuthority: evil.publicKey,
}).accounts({
  admin: evil.publicKey, config: cfg,
  program: fairId,
  programData: PublicKey.findProgramAddressSync([fairId.toBuffer()], new PublicKey('BPFLoaderUpgradeab1e11111111111111111111111'))[0],
  burnVault: pda([Buffer.from('burn_vault')])[0],
  dividendVault: pda([Buffer.from('dividend_vault')])[0], liqVault: pda([Buffer.from('liq_vault')])[0],
  opsVault: pda([Buffer.from('ops_vault')])[0],
  devVault: pda([Buffer.from('dev_vault')])[0], systemProgram: SystemProgram.programId,
}).transaction();
tx.feePayer = evil.publicKey;
tx.recentBlockhash = (await conn.getLatestBlockhash()).blockhash;
tx.sign(evil);

let rejected = false, reason = '';
try {
  const sig = await conn.sendRawTransaction(tx.serialize(), { skipPreflight: false, maxRetries: 0 });
  const st = (await conn.getSignatureStatuses([sig])).value[0];
  if (st?.err) { rejected = true; reason = JSON.stringify(st.err); }
} catch (e) {
  rejected = true;
  reason = (e.logs || []).find((l) => l.includes('Error') || l.includes('failed')) || String(e.message).split('\n')[0];
}
console.log(`${rejected ? 'PASS' : 'FAIL'}  非升级权限冒充 admin 被拒  ${rejected ? '（' + String(reason).slice(0, 100) + '）' : '—— 竟然成功了，防抢跑失效！'}`);
process.exit(rejected ? 0 : 1);
