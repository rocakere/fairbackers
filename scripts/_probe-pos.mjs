import { Connection, PublicKey } from '@solana/web3.js';
import cpAmmPkg from '@meteora-ag/cp-amm-sdk';
const { cpAmmCoder } = cpAmmPkg;
const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const DAMM = new PublicKey('cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const accs = await conn.getProgramAccounts(DAMM);
for (const a of accs) {
  const d = a.account.data;
  console.log('==', a.pubkey.toBase58(), 'len', d.length, 'disc', Buffer.from(d.slice(0, 8)).toString('hex'));
  for (const name of ['position', 'Position']) {
    try {
      const p = cpAmmCoder.accounts.decode(name, d);
      console.log('   decode', name, 'OK keys:', Object.keys(p).join(','));
      for (const [k, v] of Object.entries(p)) {
        console.log('    ', k, v && typeof v.toBase58 === 'function' ? v.toBase58() : String(v));
      }
      break;
    } catch (e) { /* next */ }
  }
}
