import fs from 'fs';
import { Connection, Keypair, PublicKey } from '@solana/web3.js';
import { DynamicBondingCurveClient } from '@meteora-ag/dynamic-bonding-curve-sdk';
import cpAmmPkg from '@meteora-ag/cp-amm-sdk';
import { getAssociatedTokenAddressSync, TOKEN_2022_PROGRAM_ID } from '@solana/spl-token';

const { CpAmm } = cpAmmPkg;
const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync('/mnt/d/flpwe3/flp-curve-lab/keys/admin.json', 'utf8'))));
const dbc = new DynamicBondingCurveClient(conn, 'confirmed');
const amm = new CpAmm(conn);
const POOL = new PublicKey('7DMMX5kZFXiKqtGRtE9MkXDozAZAUtxwoiSVCUxnyQg2');
const DAMM_CONFIG = new PublicKey('A8gMrEPJkacWkcb3DGwtJwTe16HktSEfvwtuDh2MCtck');
const DAMM = new PublicKey('cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const DEV_VAULT = new PublicKey('D4TodMoNYJkdT3bsyuph9zUBtobeUaWja9eDpbpJnp6J');
const MOTHER = new PublicKey('5LZZsCvjyxyXEBtECRw5G9KtfQwXUskUWYAmQ9Z17NPd');
const WSOL = new PublicKey('So11111111111111111111111111111111111111112');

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

const s0 = (await dbc.state.getPool(POOL)).poolState;
console.log('progress', s0.migrationProgress.toString(), 'leftoverDone', s0.isWithdrawLeftover.toString(), 'base', s0.baseReserve.toString());

// 派生 DAMM 池：seed "pool" + tokenA + tokenB + config
const cand = [MOTHER, WSOL].map((a, i) => {
  const [p] = PublicKey.findProgramAddressSync(
    [Buffer.from('pool'), MOTHER.toBuffer(), WSOL.toBuffer(), DAMM_CONFIG.toBuffer()], DAMM);
  return p;
});
console.log('damm pool candidate', cand[0].toBase58());
try {
  const st = await amm.fetchPoolState(cand[0]);
  console.log('DAMM pool OK  tokenA', st.tokenAMint.toBase58(), 'tokenB', st.tokenBMint.toBase58());
  console.log('  vaultA', st.tokenAVault.toBase58(), 'vaultB', st.tokenBVault.toBase58());
} catch (e) {
  console.log('derive candidate failed:', String(e.message).slice(0, 120));
}

if (process.env.STEP === 'leftover') {
  const devAta = getAssociatedTokenAddressSync(MOTHER, DEV_VAULT, true, TOKEN_2022_PROGRAM_ID);
  const b0 = await conn.getTokenAccountBalance(devAta).catch(() => null);
  console.log('dev ATA before', b0 ? b0.value.amount : 'none');
  const tx = await dbc.migration.withdrawLeftover({ payer: payer.publicKey, pool: POOL });
  console.log('sig', await send(tx));
  const s1 = (await dbc.state.getPool(POOL)).poolState;
  const b1 = await conn.getTokenAccountBalance(devAta).catch(() => null);
  console.log('after: base', s1.baseReserve.toString(), 'done', s1.isWithdrawLeftover.toString(), 'dev ATA', b1 ? b1.value.amount : 'none');
}
