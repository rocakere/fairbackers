import fs from 'fs';
import BN from 'bn.js';
import { Connection, Keypair, PublicKey } from '@solana/web3.js';
import { DynamicBondingCurveClient, SwapMode } from '@meteora-ag/dynamic-bonding-curve-sdk';

const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync('/mnt/d/flpwe3/flp-curve-lab/keys/admin.json', 'utf8'))));
const dbc = new DynamicBondingCurveClient(conn, 'confirmed');
const POOL = new PublicKey('7DMMX5kZFXiKqtGRtE9MkXDozAZAUtxwoiSVCUxnyQg2');

const s0 = (await dbc.state.getPool(POOL)).poolState;
console.log('before quote', s0.quoteReserve.toString(), 'progress', s0.migrationProgress.toString());

const amt = process.env.AMT || '2000000000';
try {
  const tx = await dbc.pool.swap2({
    owner: payer.publicKey,
    payer: payer.publicKey,
    pool: POOL,
    swapBaseForQuote: false,
    referralTokenAccount: null,
    swapMode: process.env.PARTIAL ? SwapMode.PartialFill : SwapMode.ExactIn,
    amountIn: new BN(amt),
    minimumAmountOut: new BN(0),
  });
  tx.feePayer = payer.publicKey;
  tx.recentBlockhash = (await conn.getLatestBlockhash()).blockhash;
  tx.sign(payer);
  const sig = await conn.sendRawTransaction(tx.serialize(), { skipPreflight: false });
  console.log('sent', sig);
  for (let i = 0; i < 60; i++) {
    const st = (await conn.getSignatureStatuses([sig])).value[0];
    if (st?.err) { console.log('ERR', JSON.stringify(st.err)); break; }
    if (st?.confirmationStatus) { console.log('OK', st.confirmationStatus); break; }
    await new Promise((r) => setTimeout(r, 1000));
  }
} catch (e) {
  console.log('THROW', e.message);
  if (e.logs) console.log(e.logs.join('\n'));
}
const s1 = (await dbc.state.getPool(POOL)).poolState;
console.log('after  quote', s1.quoteReserve.toString(), 'progress', s1.migrationProgress.toString(), 'creatorQuoteFee', s1.creatorQuoteFee.toString());
