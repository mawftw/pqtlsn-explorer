#!/bin/bash
# Start a local solana-test-validator with the sol-pqtlsn program and run `pqtlsn-sol demo` once, or
# with --loop, again and again until stopped (each run is a new seat and a new request).
#
# Needs: the pinned Rust nightly, Agave 4.0.2 on PATH, and upstream built in reference/pqtlsn:
#   (cd reference/pqtlsn/sol && cargo build --release -p pqtlsn-sol-client)
#   (cd reference/pqtlsn/sol/program && cargo-build-sbf --arch v3 -- --ignore-rust-version)
#
# Keys are throwaway and live in .local/demo/ (gitignored, wiped by every start). The validator keeps running; stop it with
#   kill "$(cat .local/demo/validator.pid)"
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
R=$ROOT/reference/pqtlsn
S=$R/sol/target/release/pqtlsn-sol
W=$ROOT/.local/demo
RPC=http://127.0.0.1:18899

rm -rf "$W" && mkdir -p "$W" && cd "$W"
solana-keygen new --no-bip39-passphrase -so payer.json
solana-keygen new --no-bip39-passphrase -so program.json
PAYER=$(solana-keygen pubkey payer.json)
PROG=$(solana-keygen pubkey program.json)
"$S" local-accounts --out accounts --owner "$PAYER" > accounts.flags
TOK=$(awk '/token.json/{print $2}' accounts.flags)
echo "$PROG" > program.id
echo "$TOK" > token.id

# shellcheck disable=SC2046
nohup solana-test-validator --ledger ledger --reset --quiet --rpc-port 18899 --faucet-port 19900 \
  --bpf-program "$PROG" "$R/sol/target/deploy/pqtlsn_sol_program.so" $(cat accounts.flags) \
  > validator.log 2>&1 &
echo $! > validator.pid

for _ in $(seq 1 60); do
  solana -u $RPC cluster-version > /dev/null 2>&1 && break
  sleep 1
done
solana -u $RPC airdrop 100 "$PAYER" > /dev/null
echo "program $PROG  token $TOK  rpc $RPC"

C=(--rpc $RPC --program "$PROG" --keypair payer.json)

# Upstream's demo (at 81ccd9e) calls close_request without close_buffer first, so its last step fails
# with IN_USE (22). Finish the flow by hand when that happens (emberian/pqtlsn#1).
run_demo() {
  local out REQ
  out=$("$S" demo "${C[@]}" --token "$TOK" 2>&1) || true
  echo "$out"
  REQ=$(echo "$out" | awk '/^request /{sub(":", "", $2); print $2; exit}')
  if [ -n "$REQ" ] && solana -u $RPC account "$REQ" > /dev/null 2>&1; then
    "$S" close-buffer "${C[@]}" --request "$REQ"
    "$S" close-request "${C[@]}" --request "$REQ" --token "$TOK"
  fi
}

run_demo
if [ "${1:-}" = "--loop" ]; then
  while true; do
    sleep 5
    run_demo
  done
fi
