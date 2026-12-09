import { Connection, PublicKey } from '@solana/web3.js';
import cpAmmPkg from '@meteora-ag/cp-amm-sdk';

const { CpAmm, cpAmmCoder } = cpAmmPkg;
const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const amm = new CpAmm(conn);
const DAMM = new PublicKey('cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const P = new PublicKey(process.env.POOL || '7hApgAoogPVuPhUFGKdVU8yTYsMrnzMoTeH1Cyd84hrc');

const accs = await conn.getProgramAccounts(DAMM);
for (const a of accs) {
  const t = cpAmmCoder.accounts.decodeAny ? null : null;
  console.log(a.pubkey.toBase58(), 'len', a.account.data.length);
}
console.log('--- try fetchPoolState ---');
try {
  const st = await amm.fetchPoolState(P);
  console.log('OK keys:', Object.keys(st).join(', '));
  console.log('tokenAMint', st.tokenAMint?.toBase58?.());
  console.log('tokenBMint', st.tokenBMint?.toBase58?.());
  console.log('tokenAVault', st.tokenAVault?.toBase58?.());
  console.log('tokenBVault', st.tokenBVault?.toBase58?.());
  console.log('tokenAFlag', st.tokenAFlag, 'tokenBFlag', st.tokenBFlag);
  console.log('creator', st.creator?.toBase58?.());
  console.log('liquidity', st.liquidity?.toString());
} catch (e) {
  console.log('fetch failed', String(e.message).slice(0, 200));
}
