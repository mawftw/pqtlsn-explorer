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
   the page's footer. It overwrites no archive, and a step that fails leaves none behind. Commit it.
2. **Pin the new build.** In `indexer/Cargo.toml`, `rev` is the commit `sol/DEVNET.md` names (never `main`). Check the
   same commit out in `reference/pqtlsn`, then:

   ```sh
   scripts/gen-layouts.sh
   cargo test -p pqtlsn-explorer-indexer
   ```

   What no longer compiles or passes is what changed. The branch `next-layouts` holds this work done ahead of time.
3. **Name the deployment.** In `indexer/deployment.json`: the new `program`, the pinned commit as `rev` (`backfill`
   refuses to run when the decoder is of another), and its `deploy_slot`, the "Last Deployed In Slot" of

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

An upgrade is itself a transaction that names the program, so `backfill` meets it in its place: it keeps everything
before it, read with the old decoder, and stops there with an error, however many builds followed. Then:

1. Let the workflow (or a local run) stop so once, and check that nothing is left unread: the `pending` table of the
   index must be empty. What the old build ran is for the old decoder only, and the new one refuses it.
2. Steps 2 to 6 above, for the build of **the upgrade it stopped at** (its slot is in the error), with no archive: the
   history goes on in one index, whose `build` table says from which slot each commit was used. Never start that index
   again from nothing. If several builds followed each other, follow each in turn.

## What was rehearsed, 2026-12-12

- `scripts/archive.sh` on the running devnet deployment (169 transactions), the page opened in a browser, then removed.
- On a local validator, upstream's program at `9846e74` deployed, extended (anyone may do that; it is no new build),
  upgraded twice at the same id between two runs, then closed: `backfill` went on after the extension, stopped at the
  first of the two upgrades, stopped there again once the program was closed, and refused to read the whole history
  as the last build's.
- The layouts of upstream's `0e45890`, on this branch: the decoder reads the transactions of upstream's test
  `reopen_returns_the_bond` (its program, run in LiteSVM) and gives both seats, the outcomes and every amount as
  that test asserts them.
- Not rehearsed: the new layouts on a live cluster or with a real prover and seat. Upstream's `0e45890` does not
  compile as a whole (its commit message says so), so `indexer/layouts.json` here comes from its generator run
  with the one missing function of `pqtlsn-mpc` stubbed, which the layouts do not use.
