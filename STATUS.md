# Status

_Last updated: 2026-12-10_

## Where we are

- Researched dregg and pqtlsn; read upstream `docs/BUILDING.md`, `DESIGN.md`, `LAYOUTS.md`, `FEEDS.md`.
- Sent the upstream author our plan for the explorer (stack above in `CLAUDE.md`), a proposal to log request
  state transitions as events, and a note that `BUILDING.md` still names old account magics. Awaiting reply.
- Project repo created with privacy hooks.
- Toolchains installed on the dev machine: Rust `nightly-2026-06-21` (via rustup), Agave 4.0.2
  (`solana-test-validator`, `cargo-build-sbf`).
- Built upstream (at `81ccd9e`): the `pqtlsn-sol` client and the program (`cargo-build-sbf --arch v3`). The
  prover (`pqtlsn-cli`) is not built yet; the demo does not need it.
- `scripts/local-demo.sh` starts a local validator with the program and runs `pqtlsn-sol demo` once. The
  full on-chain flow works: create_seat, create_request, commit, write, seal, release, open (FULFILLED,
  value "0.0421"), settle, close_buffer, close_request. After close_request the request account is gone.
- `indexer/` (Rust): decodes request and seat accounts through `pqtlsn-sol-wire` (pinned by git rev). Its
  `snapshot` binary lists them over `getProgramAccounts` at `confirmed`. Watching a demo run with it once a
  second showed CLAIMED, COMMITTED, FULFILLED, settled, then the request gone. RELEASED lasted under a second
  and was missed: polling is not enough.
- `watch` binary: `programSubscribe` at `confirmed`, then one `getProgramAccounts` read, and an
  `accountSubscribe` per account seen, because a closed account leaves the program and `programSubscribe`
  never reports the close. Each change is one JSON line (slot, address, decoded fields, raw base64 data).
  On a demo run it recorded every step: CLAIMED, COMMITTED, RELEASED, FULFILLED, settled, then the buffer
  and the request closed.
- `wasm/`: the same decoder for the browser (`scripts/build-wasm.sh`, output in `wasm/pkg`, gitignored). The
  account description lives in `indexer` behind the `json` feature, so native and wasm share one code path.
  `scripts/check-wasm.mjs` decodes every account in a `watch` log with wasm and compares: 14 of 14 the same.
- Explorer milestone 1 (`web/`, Vite + TypeScript): reads every account, follows changes over the RPC websocket
  (program and per-account subscriptions, as the indexer does), decodes in the browser with the wasm build, and
  lists requests (state badge, the trail of states seen, value, server, fees) and seats. Colours and type are
  dregg.net's: night when the system is dark, paper when light. `scripts/local-demo.sh --loop` feeds it.

- 2026-12-10 evening: moved to upstream `9152265` (request `PQSLREQC` plus retired layouts via
  `request::layout`; seat `PQSLSEA2`, retired `PQSLSEA1`, closed seats keep their owner; new state `FAULTED`).
  `snapshot` and `watch` speak HTTPS/WSS and run against devnet: 24 accounts read (1 request, 10 seats,
  11 `PQSLKEY1` key records, 1 buffer), wasm parity 24 of 24. The local demo script is not re-verified at
  this upstream commit.
- `backfill` binary: reads every transaction that called the program (`getSignaturesForAddress`, then
  `getTransaction`, oldest first, retrying on HTTP 429), names each program instruction and its accounts from
  `indexer/layouts.json` (generated from the wire crate by `scripts/gen-layouts.sh`, retired `CreateRequest`
  tags included), and appends one JSON line per instruction; a rerun only adds new transactions. On devnet:
  457 transactions, 447 program instructions, 50 requests rebuilt from the ledger though only 1 request
  account still exists. 36 ran the self-proved path to the end, 6 the pool path (with `Claim`), 2 were
  sealed and never released (seat silent), 2 settled without a commit, 1 went through a fact.

- 2026-12-11: the index is one SQLite file (`indexer/src/db.rs`): transactions, program instructions,
  token balance changes, decoded account changes, and raw bytes only for each account's last version.
  `backfill --db` and `watch --db` write it; `stats` reads it. On devnet: 469 transactions, 51 requests
  (45 proved and released, 4 settled without a proof, 2 sealed and never released), 8 seats with their
  release rate, fees paid at settlement by role. About 0.9 KB per transaction (434 KB in all).

- 2026-12-11: each transaction also keeps its fee payer, fee, compute units and the payer's whole SOL
  change, and `stats` prints what a request cost each party: upstream's `BUILDING.md` lists "a measured
  picture of what a prover spends per request against what it is offered" as missing. On devnet (634
  transactions, 77 requests): a pool prover took 5.6 transactions per request, 0.000028 SOL in fees and
  -0.000484 SOL net with rent, and was paid on average 2,070 test DREGG; a requester proving itself took
  6.7 transactions and -0.000958 SOL net. `OPEN` (about 462k compute units) and `RELEASE` (about 219k) are
  the heavy steps. The repository is public, under MIT or Apache-2.0 like upstream.

- 2026-12-11: stats page `web/stats.html` (dregg palette, light and dark, checked at phone width) draws
  `stats --json`: outcomes, seat release rates, cost per party, compute units per step, fees, volume. Every
  address links to the Solana explorer. The workflow `.github/workflows/stats.yml` (manual trigger only for
  now) rebuilds it on GitHub Actions, keeping the index in the Actions cache.
- 2026-12-11: published at https://mawftw.github.io/pqtlsn-explorer/, rebuilt hourly. The Pages build holds
  only the stats page (no wasm), and the workflow refuses to publish a build that contains a local path.
  `scripts/build-wasm.sh` remaps source paths, which the compiler otherwise embeds in the wasm.

- 2026-12-11, robustness: `backfill` keeps only `finalized` transactions; transaction reading moved to
  `indexer/src/ledger.rs` and is tested on four real devnet transactions (`indexer/tests/fixtures/`); the
  stats queries are tested on a small in-memory index (10 tests in all). The workflow publishes `index.db`
  beside the page (open data) and starts from it when the Actions cache is gone, and it fails with a clear
  error when upstream's `sol/DEVNET.md` names a devnet program other than `PROGRAM`.

- 2026-12-11: CreateRequest terms (URL, server, mode, fees, deadline) are decoded with the wire crate's
  `ix::CreateRequest::parse` and kept in `ix.fields`; retired CreateRequest tags (30, 42) are not decoded
  (their layout is not copied by hand) and keep `{}`. An older index gets the column on open, and `backfill`
  reads those transactions again once. The stats page lists the newest 200 requests with what was asked,
  the outcome, the seat fee, and links to the transactions that created and settled each.

- 2026-12-11: each seat row on the stats page has a 30-day strip, one square a day by the day a request
  settled: every sealed request released, at least one left silent, or none (`stats` section `seat_days`).

- 2026-12-11, review fixes (an independent review of the whole repo; findings checked against upstream's
  program and devnet data before fixing):
  - The publish guard scans only the files we build, not `stats.json` or `index.db`: anyone can create a
    request for a URL with `/home/` in it, which would have stopped publishing for good.
  - The CI saves the index even when `backfill` fails midway; `rpc::call` also retries HTTP 5xx and dropped
    connections.
  - A finalized signature the endpoint does not return goes to a `pending` table and is read again on the
    next run, instead of being skipped for good (a missed SETTLE would have left a request open forever).
  - A failing CREATE_SEAT (anyone can send one naming any seat) no longer doubles a seat's counts or changes
    its owner; costs count failed transactions only for requests that exist.
  - "Seat silent" now comes from the program's own `pqtlsn/silent` event (table `silent`; its tag is read
    from upstream's program source by `scripts/gen-layouts.sh`), not from "sealed and never released": a
    fact never posted or a retired layout is not the seat's fault. An older index reads its settlements
    again once (`PRAGMA user_version` 1). Devnet numbers did not change (2 silent, both with the event).

## Upstream on 2026-12-10

- 62 commits in one day. Upstream now has its own explorer (`explorer/`, `docs/EXPLORER.md`, live at
  emberian.github.io/pqtlsn/sol/explorer/) and a two-sided escrow (`sol/escrow`, `docs/ESCROW.md`), and is
  deployed on devnet (`sol/DEVNET.md`). Our original two projects now exist upstream; see `CLAUDE.md` for the
  new focus.
- emberian/pqtlsn#1 (the demo's missing `close_buffer`) is fixed upstream by `close_settled` (251d806); the
  issue has no reply and is still open.

## Next

1. Next: ideas in the open list below; the stats page covers outcomes, seats (with a 30-day strip), requests,
   costs, compute units, fees and volume.
2. Size, for later (not a problem yet): `VACUUM` the index before publishing it (the published copy is
   about 1.6x the vacuumed size), and if it grows large, store each address once and point at it (the
   `ix.accounts` JSON is most of the file).
3. Drop our demo workaround once the local demo is re-verified at the new upstream.
4. Left from the review, smaller:
   - A SETTLE after a lapsed claim only reopens the request (upstream `settle`, `claim_lapsed`): it is
     counted as settled. None on devnet yet. Telling it apart needs the request's state or its token moves.
   - The fees table's "prover" column includes the prover's bond coming back: label it "paid out at
     settlement" or take the bond out.
   - The page's "proved" share divides by all requests, open ones included; divide by settled ones.
   - Self-host the fonts (Google Fonts sees every visitor); give the build job `contents: read` only and
     `pages`/`id-token` to the deploy job; pin actions to commit SHAs.

## Open questions

- Will upstream add request state-change events? This decides between event indexing and snapshot diffing.
- Hosting: devnet now exists, so a small VPS for the watcher becomes useful; not chosen yet.
