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

To read a program's past from the ledger (every transaction that called it; a rerun only adds new ones):

```sh
cargo run --release -p pqtlsn-explorer-indexer --bin backfill -- --rpc https://api.devnet.solana.com --program <id> --out .local/history.jsonl
```

To keep a permanent log of every account change, run the indexer next to it:

```sh
cargo run --release -p pqtlsn-explorer-indexer --bin watch -- --program "$(cat .local/program.id)" --out .local/events.jsonl
```
