import fs from 'fs';
import path from 'path';
const dir = '/mnt/d/flpwe3/flp-curve-lab/node_modules/@meteora-ag/cp-amm-sdk';
const files = [];
const walk = (d) => { for (const f of fs.readdirSync(d, { withFileTypes: true })) { const p = path.join(d, f.name); if (f.isDirectory()) walk(p); else if (/\.json$/.test(f.name)) files.push(p); } };
walk(dir);
for (const f of files) {
  try {
    const j = JSON.parse(fs.readFileSync(f, 'utf8'));
    const errs = j.errors || j.idl?.errors;
    if (errs?.length) {
      const hit = errs.find((e) => e.code === 3005);
      console.log(f.replace(dir, ''), 'errors', errs.length, '| 3005 =', JSON.stringify(hit));
    }
  } catch {}
}
