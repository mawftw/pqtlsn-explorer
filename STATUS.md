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

## Found upstream

- `pqtlsn-sol demo` (at `81ccd9e`) calls `close_request` without `close_buffer` first, so its last step fails
  with `IN_USE` (custom error 22). Our script finishes the flow by hand. Reported as emberian/pqtlsn#1 with a tested one-line fix.

## Next

1. Explorer: a page per request and per seat; show the indexer's history (needs a small read API).
2. Later: store the event log in Postgres instead of a JSON-lines file; backfill from transactions.
3. Watch emberian/pqtlsn#1; drop the workaround in `scripts/local-demo.sh` once the demo is fixed.

## Open questions

- Will upstream add request state-change events? This decides between event indexing and snapshot diffing.
- Hosting: VPS choice is deferred until upstream deploys to a public cluster.
