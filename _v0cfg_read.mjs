import fs from "fs";
import { Keypair, PublicKey, Connection } from "@solana/web3.js";
const dirs=["D:/flpwe3/_w4local_keys","D:/flpwe3/_w8keys","D:/flpwe3/_w8bkeys","C:/Users/rocakere/.fair-keys"];
for(const d of dirs){for(const f of ["mother-config-keypair.json","child-config-keypair.json"]){
 const p=d+"/"+f; if(!fs.existsSync(p))continue;
 const kp=Keypair.fromSecretKey(new Uint8Array(JSON.parse(fs.readFileSync(p,"utf8"))));
 console.log(d,f,"=>",kp.publicKey.toBase58());
}}
const conn=new Connection("https://api.devnet.solana.com","confirmed");
for(const pid of ["481b8pBnm5wf3Zsku11LFW7SeSw5dnigE5oFYjMv69PY","fairMPLfy3SzF2zXoM326YFg4K4dku3b79Nq44JJd7f"]){
 const [dv]=PublicKey.findProgramAddressSync([Buffer.from("dev_vault")],new PublicKey(pid));
 console.log("dev_vault for",pid.slice(0,8),"=>",dv.toBase58());
}
const cfg=new PublicKey("DCrcwig7pCZ4rfXjiZGkk13Z9b1X2Ke7TtuEZBkxG7nc");
const ai=await conn.getAccountInfo(cfg);
console.log("v0 config account len",ai?ai.data.length:"NOT FOUND");
if(ai){const b=ai.data; for(const off of [8,40,72,104,136,168,200,232,264,296,328,360,392]) console.log("off",off,Buffer.from(b.subarray(off,off+32)).toString("base64").slice(0,44));}
