# Following a redeploy

Upstream redeploys devnet whenever its code moves, at new ids or, less often, at the same one. Our workflow stops by
itself in both cases and leaves the published page as it was. These steps bring it back. Read upstream's `sol/DEVNET.md`
first: it names the new program and the commit it was built from.

## New program id (the usual case)

1. **Archive the old deployment, before changing anything.** It needs the decoder the deployment was read with.

   ```sh
   scripts/archive.sh
   ```

   It reads the old program to its last transaction, writes `web/public/archive/<old program>/`, and links it from
   the page's footer. It overwrites nothing and, if a step fails, writes nothing. Commit it.
2. **Pin the new build.** In `indexer/Cargo.toml`, `rev` is the commit `sol/DEVNET.md` names (never `main`). Check the
   same commit out in `reference/pqtlsn`, then:

   ```sh
   scripts/gen-layouts.sh
   cargo test -p pqtlsn-explorer-indexer
   ```

   What no longer compiles or passes is what changed. The branch `next-layouts` holds this work done ahead of time.
3. **Name the deployment.** In `indexer/deployment.json`: the new `program`, and its `deploy_slot`, the "Last Deployed In
   Slot" of

   ```sh
   solana program show <new program> --url https://api.devnet.solana.com
   ```
4. **Replace the test fixtures** (`indexer/tests/fixtures/`) with transactions of the new program, saved from
   `getTransaction` at `finalized`: a settlement, one with a silent seat, a creation (a pool request and one its
   requester proves; `create` in `ledger.rs`'s tests makes them up until then), a failed one, and one that only
   mentions the program. Update the program id, and the data account, in the tests that name them.
   `reopened.json` is upstream's own test run of the program, not devnet's, and stays.
5. **Read it locally and compare.** `backfill` and `stats` into a new file under `.local/`. Check a few requests against
   upstream's explorer: outcome, seat, fees.
6. Push, then `gh workflow run stats`, look at the page, run `scripts/security-check.py`.

## Same id, another build

`backfill` compares the slot of the chain's last deployment with `indexer/deployment.json`. When another build was
deployed, it reads the transactions before that slot with the old decoder, keeps them, and stops with an error. Then:
steps 2 to 6, with no archive: the history goes on in one index, whose `build` table says from which slot each commit
was used. Let the workflow (or a local run) stop once on its own before changing the pin, so that nothing the old build did
is left for the new decoder.

## What was rehearsed, 2026-12-12

- `scripts/archive.sh` on the running devnet deployment (169 transactions), the page opened in a browser, then removed.
- Deploy, upgrade at the same id and close, with upstream's program at `9846e74` on a local validator: `backfill` read the
  first build, stopped at the upgrade twice in a row, went on after `deployment.json` changed, and read the closed
  program to its end.
- The layouts of upstream's `0e45890`, on this branch: the decoder reads the transactions of upstream's test
  `reopen_returns_the_bond` (its program, run in LiteSVM) and gives both seats, the outcomes and every amount as
  that test asserts them.
- Not rehearsed: the new layouts on a live cluster or with a real prover and seat. Upstream's `0e45890` does not
  compile as a whole (its commit message says so), so `indexer/layouts.json` here comes from its generator run
  with the one missing function of `pqtlsn-mpc` stubbed, which the layouts do not use.
