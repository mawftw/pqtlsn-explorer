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

## Upstream on 2026-12-10

- 62 commits in one day. Upstream now has its own explorer (`explorer/`, `docs/EXPLORER.md`, live at
  emberian.github.io/pqtlsn/sol/explorer/) and a two-sided escrow (`sol/escrow`, `docs/ESCROW.md`), and is
  deployed on devnet (`sol/DEVNET.md`). Our original two projects now exist upstream; see `CLAUDE.md` for the
  new focus.
- emberian/pqtlsn#1 (the demo's missing `close_buffer`) is fixed upstream by `close_settled` (251d806); the
  issue has no reply and is still open.

## Next

1. Run `watch` against devnet on a machine that stays up, and store events in Postgres instead of a
   JSON-lines file; backfill closed requests from transactions.
2. A small read API, then stats pages: seat releases and silences over time, fee totals, request volume.
3. Ask upstream whether this complements their explorer (draft note pending the maintainer's send).
4. Close or comment on emberian/pqtlsn#1 (maintainer's call); drop our demo workaround once re-verified.

## Open questions

- Will upstream add request state-change events? This decides between event indexing and snapshot diffing.
- Hosting: devnet now exists, so a small VPS for the watcher becomes useful; not chosen yet.
