// 只读扫描：devnet 上指定钱包持有的全部 SPL / Token-2022 代币。
import { Connection, PublicKey } from '@solana/web3.js';

const RPC = process.env.RPC ?? 'https://api.devnet.solana.com';
const conn = new Connection(RPC, 'confirmed');
const TOKEN = new PublicKey('TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA');
const T22 = new PublicKey('TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb');

const owners = [
  ['JAw2puw(admin/v1 payer)', 'JAw2puwRMQ3z29sv7LnHn5x12SprJfVhCg6qQUeq4DHk'],
  ['HJ5yud(主网热钱包同钥)', 'HJ5yudE7EEWaCnFvomaC9pdtwbvs5w7ZUPuJJ2Zgmwag'],
];

for (const [label, addr] of owners) {
  const pk = new PublicKey(addr);
  const sol = await conn.getBalance(pk);
  console.log(`\n=== ${label} ${addr} ===`);
  console.log(`  SOL ${(sol / 1e9).toFixed(9)}`);
  for (const [pname, prog] of [['SPL', TOKEN], ['T22', T22]]) {
    const res = await conn.getParsedTokenAccountsByOwner(pk, { programId: prog });
    if (!res.value.length) { console.log(`  ${pname}: 无`); continue; }
    for (const it of res.value) {
      const info = it.account.data.parsed.info;
      const amt = info.tokenAmount;
      if (Number(amt.amount) === 0) continue;
      console.log(`  ${pname} mint=${info.mint} amount=${amt.uiAmountString} decimals=${amt.decimals} ata=${it.pubkey.toBase58()}`);
    }
  }
}
