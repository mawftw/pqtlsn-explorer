# Status

_Last updated: 2026-12-09_

## Where we are

- Researched dregg and pqtlsn; read upstream `docs/BUILDING.md`, `DESIGN.md`, `LAYOUTS.md`, `FEEDS.md`.
- Sent the upstream author our plan for the explorer (stack above in `CLAUDE.md`), a proposal to log request
  state transitions as events, and a note that `BUILDING.md` still names old account magics. Awaiting reply.
- Project repo created with privacy hooks.

## Next

1. Install toolchains on the dev machine:
   - Rust: pinned nightly `nightly-2026-06-21`.
   - Agave 4.0.2: `solana-test-validator`, `cargo-build-sbf`.
2. Build upstream's program and `pqtlsn-sol` client from `reference/pqtlsn`. Run `pqtlsn-sol demo` against a
   local validator.
3. Explorer milestone 1: a read-only page listing requests and seats from the local validator, decoded with
   `pqtlsn-sol-wire` (wasm).

## Open questions

- Will upstream add request state-change events? This decides between event indexing and snapshot diffing.
- Hosting: VPS choice is deferred until upstream deploys to a public cluster.
