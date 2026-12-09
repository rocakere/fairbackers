import { Connection, PublicKey } from '@solana/web3.js';
import cpAmmPkg from '@meteora-ag/cp-amm-sdk';
const { derivePoolAuthority } = cpAmmPkg;
const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
console.log('damm pool_authority', derivePoolAuthority().toBase58());
for (const a of ['EqMsYXWgfyJ6hQCdGj4Lgw4ifgeM66q2zTTWkW96THSB', '3xykvjvQdvhc7oYwP6TyFjK2WmhfjvrFTgTYzZtTGYWH']) {
  const i = await conn.getParsedAccountInfo(new PublicKey(a));
  console.log(a, 'authority', i.value.data.parsed.info.owner);
}
const pool = new PublicKey('7hApgAoogPVuPhUFGKdVU8yTYsMrnzMoTeH1Cyd84hrc');
console.log('pool', pool.toBase58());
