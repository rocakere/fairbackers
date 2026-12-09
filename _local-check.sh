#!/usr/bin/env bash
export PATH="$HOME/.cargo/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
R="-u http://127.0.0.1:8899"
for a in dbcij3LWUppWqq96dh6gJWwBifmcGfLSB5D4DuSMaqN \
         cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG \
         TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb \
         TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA \
         So11111111111111111111111111111111111111112 \
         A8gMrEPJkacWkcb3DGwtJwTe16HktSEfvwtuDh2MCtck; do
  echo -n "$a : "
  solana $R account "$a" 2>&1 | grep -E 'Owner|Lamports' | tr '\n' ' '
  echo
done
echo -n "payer balance: "; solana $R balance JAw2puwRMQ3z29sv7LnHn5x12SprJfVhCg6qQUeq4DHk 2>&1
