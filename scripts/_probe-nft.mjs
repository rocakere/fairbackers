import { Connection, PublicKey } from '@solana/web3.js';
import { TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID, getAssociatedTokenAddressSync } from '@solana/spl-token';
const conn = new Connection('http://127.0.0.1:8899', 'confirmed');
const NFT = new PublicKey('5ESSbv4JNA4aF68FPxLVmqSB7xbSjCBncFcQJ5omKqRb');
const info = await conn.getAccountInfo(NFT);
console.log('mint owner program', info.owner.toBase58(), 'len', info.data.length);
const cfg = new PublicKey('x9wxnEnEGQvJ6whyivu1nqViNfM7TP1SexjzQuaG4gc');
for (const p of [TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID]) {
  const ata = getAssociatedTokenAddressSync(NFT, cfg, true, p);
  console.log(p.toBase58().slice(0, 8), ata.toBase58(), !!(await conn.getAccountInfo(ata)));
}
const byOwner = await conn.getTokenAccountsByOwner(cfg, { mint: NFT });
byOwner.value.forEach((a) => console.log('holder', a.pubkey.toBase58()));
