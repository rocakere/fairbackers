// 单独补跑 bind_pool（e2e 已在迁移后中断），用链上真实 NFT 持币账户。
import fs from 'fs';
import * as anchorPkg from '@coral-xyz/anchor';
import { Connection, Keypair, PublicKey } from '@solana/web3.js';
const TOKEN_PROGRAM_ID = new PublicKey('TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA');
const TOKEN_2022_PROGRAM_ID = new PublicKey('TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb');
import cpAmmPkg from '@meteora-ag/cp-amm-sdk';

const anchor = anchorPkg.default ?? anchorPkg;
const { CpAmm } = cpAmmPkg;
const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync('/mnt/d/flpwe3/flp-curve-lab/keys/admin.json', 'utf8'))));
const idl = JSON.parse(fs.readFileSync('/mnt/d/fair/program/target/idl/fair_core.json', 'utf8'));
const fairId = new PublicKey(idl.address);
const provider = new anchor.AnchorProvider(conn, new anchor.Wallet(payer), { commitment: 'confirmed' });
const send = async (tx) => {
  tx.feePayer = payer.publicKey;
  tx.recentBlockhash = (await conn.getLatestBlockhash()).blockhash;
  tx.sign(payer);
  let sig;
  try { sig = await conn.sendRawTransaction(tx.serialize(), { skipPreflight: false, maxRetries: 5 }); }
  catch (e) { console.log('ERR:', String(e.message).slice(0, 120)); console.log(((e.logs)||[]).slice(-6).join('\n')); throw e; }
  for (let i = 0; i < 90; i++) {
    const st = (await conn.getSignatureStatuses([sig])).value[0];
    if (st?.err) throw new Error('tx err ' + JSON.stringify(st.err));
    if (st?.confirmationStatus === 'confirmed' || st?.confirmationStatus === 'finalized') return sig;
    await new Promise((r) => setTimeout(r, 1000));
  }
  throw new Error('unconfirmed');
};
provider.sendAndConfirm = send;
const fair = new anchor.Program(idl, provider);
const pda = (s) => PublicKey.findProgramAddressSync(s, fairId)[0];

const DAMM_PROGRAM = new PublicKey('cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const DAMM_POOL = new PublicKey(process.argv[2] || '7hApgAoogPVuPhUFGKdVU8yTYsMrnzMoTeH1Cyd84hrc');
const MOTHER = new PublicKey('5LZZsCvjyxyXEBtECRw5G9KtfQwXUskUWYAmQ9Z17NPd');
const CONFIG = pda([Buffer.from('config')]);
const TC = pda([Buffer.from('token_config'), MOTHER.toBuffer()]);

const amm = new CpAmm(conn);
const st = await amm.fetchPoolState(DAMM_POOL);
const aIsMint = st.tokenAMint.equals(MOTHER);

// 池里所有 position，挑 NFT 由 config 持有的那把
const accs = await conn.getProgramAccounts(DAMM_PROGRAM, {
  filters: [{ dataSize: 408 }],
});
const positions = accs
  .filter((a) => {
    try { return cpAmmPkg.cpAmmCoder.accounts.decode('Position', a.account.data).pool.equals(DAMM_POOL); } catch { return false; }
  })
  .map((a) => ({ addr: a.pubkey, pos: cpAmmPkg.cpAmmCoder.accounts.decode('Position', a.account.data) }));
console.log('positions', positions.length);
let locked = null;
for (const p of positions) {
  const pos = p.pos;
  const holders = await conn.getTokenLargestAccounts(pos.nft_mint);
  const nftAcc = holders.value[0]?.address;
  if (!nftAcc) continue;
  const ai = await conn.getAccountInfo(nftAcc);
  const owner = new PublicKey(ai.data.subarray(32, 64));
  if (owner.equals(CONFIG)) { locked = { pos, nftAcc, addr: p.addr }; break; }
}
if (!locked) { console.log('没有 config 持有的 position'); process.exit(1); }

const tcBefore = await fair.account.tokenConfig.fetch(TC);
console.log('bind 前 tc.pool =', tcBefore.pool.toBase58());
const sig = await provider.sendAndConfirm(await fair.methods.bindPool().accounts({
  config: CONFIG, tokenConfig: TC, mint: MOTHER,
  allowedDamm: pda([Buffer.from('allowed_damm'), DAMM_PROGRAM.toBuffer()]), dammProgram: DAMM_PROGRAM,
  pool: DAMM_POOL, position: locked.addr, positionNft: locked.pos.nft_mint,
  vaultA: st.tokenAVault, vaultB: st.tokenBVault,
  tokenAProgram: aIsMint ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID,
  tokenBProgram: aIsMint ? TOKEN_PROGRAM_ID : TOKEN_2022_PROGRAM_ID,
}).remainingAccounts([
  { pubkey: locked.nftAcc, isSigner: false, isWritable: false },
  { pubkey: tcBefore.curvePool, isSigner: false, isWritable: false },
]).transaction(), []);
const tc = await fair.account.tokenConfig.fetch(TC);
console.log('bind 成功', sig.slice(0, 10) + '…');
console.log('tc.pool     =', tc.pool.toBase58(), tc.pool.equals(DAMM_POOL) ? '== DAMM_POOL ✅' : '≠');
console.log('tc.position =', tc.position.toBase58(), tc.position.equals(locked.addr) ? '== position ✅' : '≠');
console.log('tc.migrated =', tc.migrated);
