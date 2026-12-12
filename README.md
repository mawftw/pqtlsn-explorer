# pqtlsn-explorer

A lasting index and stats for [sol-pqtlsn](https://github.com/emberian/pqtlsn), the post-quantum TLS notary
on Solana: every request and seat change kept for good, and what that history says (request volume, how
requests ended, how often each seat released what was sealed under it, fees paid at settlement).

This is an independent community project, not part of pqtlsn and not run by its author. It complements
upstream's own [explorer](https://emberian.github.io/pqtlsn/sol/explorer/), which reads the chain live and
keeps nothing; this project keeps the history that a live page cannot. All decoding goes through upstream's
`pqtlsn-sol-wire` crate. Every number comes from public chain data and can be checked against the ledger.

Early work in progress, running against sol-pqtlsn's devnet deployment and a local validator. See
[`STATUS.md`](STATUS.md) for progress.

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your
option, like upstream.

## Run it locally

Needs Rust `nightly-2026-06-21`, Agave 4.0.2, Node 22, the `wasm32-unknown-unknown` target and
`wasm-bindgen-cli` 0.2.130, and upstream checked out and built in `reference/pqtlsn` (see the comments at the
top of `scripts/local-demo.sh`).

```sh
scripts/build-wasm.sh                 # the account decoder for the browser
scripts/local-demo.sh --loop          # a local validator, with the demo running again and again
(cd web && npm install && npm run dev) # the explorer at http://localhost:5173
```

Stop the demo loop with Ctrl-C, then the validator with `kill "$(cat .local/demo/validator.pid)"`.

The index is one SQLite file. `backfill` reads a program's past from the ledger into it (every
transaction that called it; a rerun only adds new ones), `watch` adds every account change as it
happens, and `stats` prints what the index says (volume, outcomes, seat reliability, fees, and what a
request cost each party in SOL):

```sh
cargo run --release -p pqtlsn-explorer-indexer --bin backfill -- --rpc https://api.devnet.solana.com --program <id> --db .local/devnet.db
cargo run --release -p pqtlsn-explorer-indexer --bin watch -- --rpc https://api.devnet.solana.com --ws wss://api.devnet.solana.com --program <id> --db .local/devnet.db
cargo run --release -p pqtlsn-explorer-indexer --bin stats -- --db .local/devnet.db
```

`stats --json > web/public/stats.json` writes the same numbers for the stats page (`web/stats.html`, served by
`npm run dev` at http://localhost:5173/stats.html). `.github/workflows/stats.yml` runs `backfill` and `stats` on
GitHub Actions and publishes that page to GitHub Pages, so it needs no machine of ours to stay current. The index itself is
published beside the page as open data (`index.db`, SQLite), and is where a run starts if the Actions cache is
gone.

Against the local demo, leave out `--rpc` and `--ws` and use `--program "$(cat .local/demo/program.id)"`. `watch --out
FILE` also writes each change as a JSON line with its raw bytes, the input of `scripts/check-wasm.mjs`.
