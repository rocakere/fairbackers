import { Connection, PublicKey } from '@solana/web3.js';
import { DynamicBondingCurveClient } from '@meteora-ag/dynamic-bonding-curve-sdk';
const c = new Connection('http://127.0.0.1:8899', 'confirmed');
const dbc = new DynamicBondingCurveClient(c, 'confirmed');
const cfg = new PublicKey(process.env.CFG || '6dR9DxZBCVFcfhGtwJdQmZmnJfKTaR1XPqopMzvmU7j4');
const pc = await dbc.state.getPoolConfig(cfg);
const show = ['sqrtStartPrice', 'migrationSqrtPrice', 'migrationQuoteThreshold', 'migrationBaseThreshold',
  'swapBaseAmount', 'leftover', 'totalTokenSupply', 'creatorTradingFeePercentage', 'migrationOption', 'migrationFeeOption'];
for (const k of show) {
  const v = pc[k];
  if (v === undefined) { console.log(k, '(absent)'); continue; }
  if (v && typeof v.toBase58 === 'function') console.log(k, v.toBase58());
  else if (v && typeof v === 'object' && v.toString) console.log(k, v.toString(), 'hex=' + v.toString(16));
  else console.log(k, String(v));
}
const pool = new PublicKey(process.env.POOL || '7DMMX5kZFXiKqtGRtE9MkXDozAZAUtxwoiSVCUxnyQg2');
const s = (await dbc.state.getPool(pool)).poolState;
const base = BigInt(s.baseReserve.toString());
console.log('--- pool ---');
console.log('baseReserve', base.toString(), '(', Number(base) / 1e6, '枚 )');
console.log('quoteReserve', s.quoteReserve.toString(), '(', Number(s.quoteReserve.toString()) / 1e9, 'SOL )');
console.log('sqrtPrice hex', s.sqrtPrice.toString(16));
console.log('progress', s.migrationProgress.toString(), 'finishCurveTimestamp', s.finishCurveTimestamp.toString());
