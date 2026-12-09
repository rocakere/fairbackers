// 定位 DBC PoolConfig / VirtualPool 里几个关键 u64 的字节偏移。
// 只读公共账户，不涉及私钥。
import { Connection, PublicKey } from "@solana/web3.js";

const conn = new Connection("https://api.devnet.solana.com", "confirmed");

const POOL_CFG = "G11CkkSzLYWDCdcwDUyfcUYHLKShciCdTms46t4W44bz";
const V0_POOL = "HqG3HjL6Jv5imdJEPXqno2BmxYNJWL8hoiBW9Rd5uryT";

const INTEREST = {
  "50M_raw": 50_000_000n * 1_000_000n,
  "400SOL": 400n * 1_000_000_000n,
  "1B_raw": 1_000_000_000n * 1_000_000n,
  "950M_raw": 950_000_000n * 1_000_000n,
  "300M_raw": 300_000_000n * 1_000_000n,
  "1B_ui": 1_000_000_000n,
  "30pct": 30n,
  "100pct": 100n,
};

function u64At(d, off) {
  return d.readBigUInt64LE(off);
}

async function scan(label, addr) {
  const info = await conn.getAccountInfo(new PublicKey(addr));
  if (!info) return console.log("==", label, addr, "not found");
  const d = info.data;
  console.log("==", label, addr, "owner", info.owner.toBase58(), "len", d.length, "disc", [...d.subarray(0, 8)]);
  const hits = [];
  for (let off = 8; off + 8 <= d.length; off += 1) {
    const v = u64At(d, off);
    for (const [n, want] of Object.entries(INTEREST)) {
      if (v === want) hits.push(`${n}@${off}`);
    }
  }
  console.log("   u64 hits:", hits.join(" "));
  // 打印前 200 字节的十六进制，便于看结构
  console.log("   head:", d.subarray(0, 200).toString("hex"));
}

await scan("PoolConfig", POOL_CFG);
await scan("v0 mother pool", V0_POOL);
