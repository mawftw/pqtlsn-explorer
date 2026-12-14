# pqtlsn-explorer

A lasting index and stats for [sol-pqtlsn](https://github.com/emberian/pqtlsn), the post-quantum TLS notary
on Solana: every transaction that called the program, kept for as long as that program runs (a redeploy starts a new
index; `docs/REDEPLOY.md`), and what that history says (request volume, how
requests ended, how often each seat released what was sealed under it, fees paid at settlement).

This is an independent community project, not part of pqtlsn and not run by its author. It complements
upstream's own [explorer](https://emberian.github.io/pqtlsn/sol/explorer/), which reads the chain live and
keeps nothing; this project keeps the history that a live page cannot. All decoding goes through upstream's
own crates (`pqtlsn-sol-wire`, and the registry sentry's and lockfile attestation's). Every number about the program
comes from public chain data and can be checked against the ledger; the API table and the notes in `docs/` that give
session times or memory are our own measurements, and say so.

The page: https://mawftw.github.io/pqtlsn-explorer/. Early work in progress, running against sol-pqtlsn's devnet
deployment and a local validator. See
[`STATUS.md`](STATUS.md) for progress.

Measurements from running a seat of our own on devnet:

- [`docs/DEVNET-TRIAL-COST.md`](docs/DEVNET-TRIAL-COST.md): what eight devnet requests cost the prover and the seat, every
  fee linked to its transaction (2026-12-14).
- [`docs/REPRODUCIBLE-BUILD.md`](docs/REPRODUCIBLE-BUILD.md): pqtlsn v0.1.0's four Linux binaries rebuilt from source,
  byte for byte the release's.

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT), at your
option, like upstream.

## Run it locally

Needs Rust `nightly-2026-06-21` and Node 24.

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
`npm run dev` at http://localhost:5173/stats.html). With `--archive web/public/archive/<id>/index.db` it also lists the seat
owners and requesters seen in that earlier deployment too, with their first transaction in each. `.github/workflows/stats.yml` runs `backfill` and `stats` on
GitHub Actions and publishes that page to GitHub Pages, so it needs no machine of ours to stay current. The index itself is
published beside the page as open data (`index.db`, SQLite, with its SHA-256 in `index.db.sha256`), and is where a run starts if the Actions cache is
gone.

Against a validator of your own (upstream's `docs/BUILDING.md`: `pqtlsn-sol local up`), leave out `--rpc` and `--ws` and
give the program id it prints. `watch --out
FILE` also writes each change as a JSON line with its raw bytes.
