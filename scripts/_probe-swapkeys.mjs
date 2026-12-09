import fs from 'fs';
import BN from 'bn.js';
import { Connection, Keypair, PublicKey } from '@solana/web3.js';
import { TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID } from '@solana/spl-token';
import cpAmmPkg from '@meteora-ag/cp-amm-sdk';
const { CpAmm } = cpAmmPkg;
const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const amm = new CpAmm(conn);
const payer = Keypair.fromSecretKey(Uint8Array.from(JSON.parse(fs.readFileSync('/mnt/d/flpwe3/flp-curve-lab/keys/admin.json', 'utf8'))));
const POOL = new PublicKey('7hApgAoogPVuPhUFGKdVU8yTYsMrnzMoTeH1Cyd84hrc');
const WSOL = new PublicKey('So11111111111111111111111111111111111111112');
const st = await amm.fetchPoolState(POOL);
const progA = Number(st.tokenAFlag) === 1 ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID;
const progB = Number(st.tokenBFlag) === 1 ? TOKEN_2022_PROGRAM_ID : TOKEN_PROGRAM_ID;
const tx = await amm.swap({
  payer: payer.publicKey, pool: POOL, inputTokenMint: WSOL, outputTokenMint: st.tokenAMint,
  amountIn: new BN('1000000'), minimumAmountOut: new BN(0),
  tokenAMint: st.tokenAMint, tokenBMint: st.tokenBMint,
  tokenAVault: st.tokenAVault, tokenBVault: st.tokenBVault,
  tokenAProgram: progA, tokenBProgram: progB,
  referralTokenAccount: null,
});
const DAMM = new PublicKey('cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const ix = tx.instructions.find((i) => i.programId.equals(DAMM));
console.log('program', ix.programId.toBase58());
ix.keys.forEach((k, i) => console.log(i, k.pubkey.toBase58(), k.isSigner ? 'S' : '-', k.isWritable ? 'W' : '-'));
