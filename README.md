# pqtlsn-explorer

An explorer for [sol-pqtlsn](https://github.com/emberian/pqtlsn) requests, seats and fees. Later, an escrow
that releases funds when an HTTPS API returns a value.

Early work in progress. sol-pqtlsn is not deployed to a public cluster yet, so everything here runs against a
local validator.

See [`STATUS.md`](STATUS.md) for progress.

## Run it locally

Needs Rust `nightly-2026-06-21`, Agave 4.0.2, Node 22, the `wasm32-unknown-unknown` target and
`wasm-bindgen-cli` 0.2.130, and upstream checked out and built in `reference/pqtlsn` (see the comments at the
top of `scripts/local-demo.sh`).

```sh
scripts/build-wasm.sh                 # the account decoder for the browser
scripts/local-demo.sh --loop          # a local validator, with the demo running again and again
(cd web && npm install && npm run dev) # the explorer at http://localhost:5173
```

Stop the demo loop with Ctrl-C, then the validator with `kill "$(cat .local/validator.pid)"`.

The index is one SQLite file. `backfill` reads a program's past from the ledger into it (every
transaction that called it; a rerun only adds new ones), `watch` adds every account change as it
happens, and `stats` prints what the index says (volume, outcomes, seat reliability, fees):

```sh
cargo run --release -p pqtlsn-explorer-indexer --bin backfill -- --rpc https://api.devnet.solana.com --program <id> --db .local/devnet.db
cargo run --release -p pqtlsn-explorer-indexer --bin watch -- --rpc https://api.devnet.solana.com --ws wss://api.devnet.solana.com --program <id> --db .local/devnet.db
cargo run --release -p pqtlsn-explorer-indexer --bin stats -- --db .local/devnet.db
```

Against the local demo, leave out `--rpc` and `--ws` and use `--program "$(cat .local/program.id)"`. `watch --out
FILE` also writes each change as a JSON line with its raw bytes, the input of `scripts/check-wasm.mjs`.
