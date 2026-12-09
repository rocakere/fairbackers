// 探测 DBC PoolConfig 布局：找出 leftover_receiver 的字节偏移。
// 不涉及任何私钥；只读 devnet 公共账户。
import { Connection, PublicKey } from "@solana/web3.js";

const CFG = [
  "A8gMrEPJkacWkcb3DGwtJwTe16HktSEfvwtuDh2MCtck",
  "G11CkkSzLYWDCdcwDUyfcUYHLKShciCdTms46t4W44bz",
];
const V0 = new PublicKey("481b8pBnm5wf3Zsku11LFW7SeSw5dnigE5oFYjMv69PY");
const WSOL = new PublicKey("So11111111111111111111111111111111111111112");
const devVault = PublicKey.findProgramAddressSync([Buffer.from("dev_vault")], V0)[0];

const conn = new Connection("https://api.devnet.solana.com", "confirmed");
console.log("v0 dev_vault:", devVault.toBase58());

const offsets = (buf, needle) => {
  const out = [];
  let i = 0;
  while (true) {
    const k = buf.indexOf(needle, i);
    if (k < 0) break;
    out.push(k);
    i = k + 1;
  }
  return out;
};

for (const c of CFG) {
  const info = await conn.getAccountInfo(new PublicKey(c));
  if (!info) { console.log("==", c, "not found"); continue; }
  const d = info.data;
  console.log("==", c, "owner", info.owner.toBase58(), "len", d.length);
  console.log("   disc", [...d.subarray(0, 8)]);
  console.log("   WSOL at", offsets(d, WSOL.toBuffer()));
  console.log("   v0 dev_vault at", offsets(d, devVault.toBuffer()));
  // 把所有 32 字节窗口打印成 base58 的前 12 个候选，人工辨认
  const lens = [];
  for (let off = 8; off + 32 <= Math.min(d.length, 400); off += 1) {
    const pk = new PublicKey(d.subarray(off, off + 32));
    const s = pk.toBase58();
    if (!/^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(s)) continue;
    lens.push([off, s]);
  }
  console.log("   windows:", lens.slice(0, 24).map(([o, s]) => `${o}:${s.slice(0, 8)}`).join(" "));
}
