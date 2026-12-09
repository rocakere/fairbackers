import fs from 'fs';
import * as anchorPkg from '@coral-xyz/anchor';
import { Connection, Keypair, PublicKey, SystemProgram } from '@solana/web3.js';
import { getAssociatedTokenAddressSync, TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID, ASSOCIATED_TOKEN_PROGRAM_ID } from '@solana/spl-token';
import cpAmmPkg from '@meteora-ag/cp-amm-sdk';
const anchor = anchorPkg.default ?? anchorPkg;
const { CpAmm, derivePoolAuthority } = cpAmmPkg;

const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const payer = Keypair.generate();
const idl = JSON.parse(fs.readFileSync('/mnt/d/fair/program/target/idl/fair_core.json', 'utf8'));
const provider = new anchor.AnchorProvider(conn, new anchor.Wallet(payer), {});
const fair = new anchor.Program(idl, provider);
const WSOL = new PublicKey('So11111111111111111111111111111111111111112');
const DAMM = new PublicKey('cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG');
const MOTHER = new PublicKey('5LZZsCvjyxyXEBtECRw5G9KtfQwXUskUWYAmQ9Z17NPd');
const cfg = new PublicKey('x9wxnEnEGQvJ6whyivu1nqViNfM7TP1SexjzQuaG4gc');
const TC = new PublicKey('72u1dsZGqdj8fJNzF3NPgJmRMbFVaYR3qiG3rwJkoahZ');

const ins = await fair.methods.claimPoolFee().accounts({
  config: cfg, tokenConfig: TC, fairMint: MOTHER, wsolMint: WSOL,
  wsolAta: WSOL, pairAta: MOTHER,
  allowedDamm: PublicKey.default, dammProgram: DAMM,
  pool: MOTHER, poolAuthority: derivePoolAuthority(),
  tokenAVault: MOTHER, tokenBVault: MOTHER,
  position: MOTHER, positionNftAccount: MOTHER,
  eventAuthority: MOTHER,
  tokenAProgram: TOKEN_2022_PROGRAM_ID, tokenBProgram: TOKEN_PROGRAM_ID,
  associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ID, systemProgram: SystemProgram.programId,
}).instruction();
console.log('keys count', ins.keys.length);
ins.keys.forEach((k, i) => console.log(i, k.pubkey.toBase58(), k.isSigner ? 'S' : '', k.isWritable ? 'W' : ''));
