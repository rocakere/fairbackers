import { Connection, PublicKey } from '@solana/web3.js';
import { DynamicBondingCurveClient } from '@meteora-ag/dynamic-bonding-curve-sdk';
const c = new Connection('http://127.0.0.1:8899', 'confirmed');
const dbc = new DynamicBondingCurveClient(c, 'confirmed');
const pool = new PublicKey(process.env.POOL || '7DMMX5kZFXiKqtGRtE9MkXDozAZAUtxwoiSVCUxnyQg2');
const s = (await dbc.state.getPool(pool)).poolState;
for (const [k, v] of Object.entries(s)) {
  if (v && typeof v.toBase58 === 'function') console.log(k, v.toBase58());
  else if (v && typeof v === 'object') console.log(k, JSON.stringify(v));
  else console.log(k, String(v));
}
