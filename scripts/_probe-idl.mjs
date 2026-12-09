import fs from 'fs';
const idl = JSON.parse(fs.readFileSync('/mnt/d/fair/program/target/idl/fair_core.json', 'utf8'));
for (const n of ['create_child_token', 'split_child_fees', 'claim_curve_fees']) {
  const i = idl.instructions.find((x) => x.name === n);
  console.log(`\n=== ${n}`);
  console.log('args:', JSON.stringify(i.args));
  console.log('accts:', i.accounts.map((a) => `${a.name}${a.isMut ? '(m)' : ''}${a.isSigner ? '(s)' : ''}`).join(', '));
}
