import fs from 'fs';
import BN from 'bn.js';
import { Connection, Keypair, PublicKey } from '@solana/web3.js';
import { DynamicBondingCurveClient } from '@meteora-ag/dynamic-bonding-curve-sdk';

const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync('/mnt/d/flpwe3/flp-curve-lab/keys/admin.json', 'utf8'))));
const dbc = new DynamicBondingCurveClient(conn, 'confirmed');
const POOL = new PublicKey('7DMMX5kZFXiKqtGRtE9MkXDozAZAUtxwoiSVCUxnyQg2');
const DAMM_CONFIG = new PublicKey('A8gMrEPJkacWkcb3DGwtJwTe16HktSEfvwtuDh2MCtck');
const DEV_VAULT = new PublicKey('D4TodMoNYJkdT3bsyuph9zUBtobeUaWja9eDpbpJnp6J');
const MOTHER = new PublicKey('5LZZsCvjyxyXEBtECRw5G9KtfQwXUskUWYAmQ9Z17NPd');

const send = async (tx, extra = []) => {
  if (!tx.recentBlockhash) tx.recentBlockhash = (await conn.getLatestBlockhash()).blockhash;
  tx.feePayer = payer.publicKey;
  tx.partialSign(payer, ...extra);
  const sig = await conn.sendRawTransaction(tx.serialize(), { skipPreflight: false });
  for (let i = 0; i < 90; i++) {
    const st = (await conn.getSignatureStatuses([sig])).value[0];
    if (st?.err) throw new Error('tx err ' + JSON.stringify(st.err) + ' ' + sig);
    if (st?.confirmationStatus) return sig;
    await new Promise((r) => setTimeout(r, 1000));
  }
  return sig;
};

const step = process.env.STEP || 'leftover';
const s0 = (await dbc.state.getPool(POOL)).poolState;
console.log('progress', s0.migrationProgress.toString(), 'leftoverDone', s0.isWithdrawLeftover.toString(), 'base', s0.baseReserve.toString());

if (step === 'leftover') {
  if (Number(s0.isWithdrawLeftover) === 1) console.log('leftover SKIP');
  else {
    const tx = await dbc.migration.withdrawLeftover({ payer: payer.publicKey, pool: POOL });
    console.log('sig', await send(tx));
  }
  const s1 = (await dbc.state.getPool(POOL)).poolState;
  console.log('after leftover: base', s1.baseReserve.toString(), 'done', s1.isWithdrawLeftover.toString());
  const bal = await conn.getTokenAccountBalance(
    (await import('@solana/spl-token')).getAssociatedTokenAddressSync(MOTHER, DEV_VAULT, true, new PublicKey('TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb')),
  ).catch(() => null);
  console.log('dev_vault base ATA', bal ? bal.value.amount : 'none');
}

if (step === 'migrate') {
  const res = await dbc.migration.migrateToDammV2({ payer: payer.publicKey, pool: POOL, dammConfig: DAMM_CONFIG });
  const extra = [res.firstPositionNftKeypair, res.secondPositionNftKeypair].filter(Boolean);
  console.log('sig', await send(res.transaction, extra));
  const s2 = (await dbc.state.getPool(POOL)).poolState;
  console.log('migrated', s2.isMigrated.toString(), 'dammV2Pool', s2.dammV2Pool?.toBase58?.() ?? s2.dammPool?.toBase58?.());
  console.log('progress', s2.migrationProgress.toString());
}
