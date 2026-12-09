import { Connection, PublicKey } from "@solana/web3.js";
const conn = new Connection("https://api.devnet.solana.com", "confirmed");
const POOL = "HqG3HjL6Jv5imdJEPXqno2BmxYNJWL8hoiBW9Rd5uryT";
const CFG = "G11CkkSzLYWDCdcwDUyfcUYHLKShciCdTms46t4W44bz";
const MINT = "Ev6tvXxNAkPqUeMrKHLLBWJMiD8MqGDEWib2DTkUQ9mh";
const WSOL = "So11111111111111111111111111111111111111112";

const info = await conn.getAccountInfo(new PublicKey(POOL));
const d = info.data;
const find = (b58) => {
  const n = new PublicKey(b58).toBuffer();
  const out = [];
  let i = 0;
  while (true) { const k = d.indexOf(n, i); if (k < 0) break; out.push(k); i = k + 1; }
  return out;
};
console.log("len", d.length, "disc", [...d.subarray(0, 8)]);
for (const [n, a] of [["cfg", CFG], ["mint", MINT], ["wsol", WSOL]]) console.log(n, a, "at", find(a));
// 逐 32 字节打印，标出全零与非零
for (let off = 8; off + 32 <= 424; off += 32) {
  const pk = new PublicKey(d.subarray(off, off + 32)).toBase58();
  console.log(off, d.subarray(off, off + 32).equals(Buffer.alloc(32)) ? "ZERO" : pk);
}
// 关键 u64
for (const off of [104, 112, 136, 176, 208, 216, 232, 240, 248, 256, 264]) {
  if (off + 8 <= d.length) console.log("u64@" + off, d.readBigUInt64LE(off).toString());
}
