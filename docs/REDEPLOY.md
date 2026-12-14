# Following a redeploy

Upstream redeploys devnet whenever its code moves, at new ids or, less often, at the same one. Our workflow stops by
itself in both cases and leaves the published page as it was. These steps bring it back. Read upstream's `sol/DEVNET.md`
first: it names the new program and the commit it was built from.

We follow the program that runs and keep no archive of the one before it (decided 2026-12-12): once the page is
published for the new program, the old one's index is gone from it. `6XuB9…`, archived before that, stays as it is.

## New program id (the usual case)

1. **Pin the new build.** In `indexer/Cargo.toml` and `apis/Cargo.toml`, every `rev` is the commit `sol/DEVNET.md`
   names (never `main`; `security-check.py` refuses two commits). Check the
   same commit out in `reference/pqtlsn`, then:

   ```sh
   scripts/gen-layouts.sh
   cargo test -p pqtlsn-explorer-indexer
   ```

   What no longer compiles or passes is what changed.
2. **Name the deployments.** In `indexer/deployment.json`, under each program's row name in `sol/DEVNET.md`
   (`sol-pqtlsn`, `registry sentry`, `lockfile attestation`, `conditional payments (escrow)`, `feeds`): the new `program`, the pinned commit as
   `rev` (`backfill` refuses to run when the decoder is of another), its `deploy_slot`, the "Last Deployed In Slot" of

   ```sh
   solana program show <new program> --url https://api.devnet.solana.com
   ```

   the executable's `sha256` and the `deploy_tx`, as `sol/DEVNET.md` gives them. `index` names the published index of a
   program we decode; one without it is shown as having no transaction but its deployment, and the workflow stops once it
   has more. `scripts/security-check.py` compares all of it with the chain and with `sol/DEVNET.md`.
3. **Replace the test fixtures** (`indexer/tests/fixtures/`; the registry sentry's are `sentry_*.json`, the lockfile attestation's `lockfile_*.json`) with transactions of the new program, saved from
   `getTransaction` at `finalized`: a settlement alone in its transaction, a creation by a pool request and one its
   requester proves, and all of a request that was reopened because its first seat did not release. Update the program id,
   the seats and the amounts in the tests that name them. `failed.json` and `no_program_ix.json` are of `GV2f…`, and stay:
   what they test names no layout. Where devnet has no such transaction yet, say so here.
4. **Read it locally and compare.** `backfill` and `stats` into a new file under `.local/`. Check a few requests against
   upstream's explorer: outcome, seat, fees.
5. Push, then `gh workflow run stats`, look at the page, run `scripts/security-check.py`.

## Same id, another build

An upgrade is itself a transaction that names the program, so `backfill` meets it in its place: it keeps everything
before it, read with the old decoder, and stops there with an error, however many builds followed. Then:

1. Let the workflow (or a local run) stop so once, and check that nothing is left unread: the `pending` table of the
   index must be empty. What the old build ran is for the old decoder only, and the new one refuses it.
2. The steps above, for the build of **the upgrade it stopped at** (its slot is in the error): the history goes on in
   one index, whose `build` table says from which slot each commit was used. Never start that index again from nothing.
   If several builds followed each other, follow each in turn.

## What was rehearsed, 2026-12-12

- On a local validator, upstream's program at `9846e74` deployed, extended (anyone may do that; it is no new build),
  upgraded twice at the same id between two runs, then closed: `backfill` went on after the extension, stopped at the
  first of the two upgrades, stopped there again once the program was closed, and refused to read the whole history
  as the last build's.
- The steps above, on devnet, from `GV2f…` (`9846e74`) to `aQTLjz5u…` (`1b44a7f`): all 201 transactions read. Four
  requests compared with upstream's explorer (`STATUS.md`).
- 2026-12-13, from `aQTLjz5u…` to `FHrPFENU…`: new ids and a new DREGG test mint (`3UMgqvv…`), built from `4b7a520`
  (whose `sol/program` is `1b44a7f`'s; the mint is built in, so the SHA-256 is new). Step 2 changed, and the pin moved to
  `4b7a520`, with the same generated layouts. The fixtures stay those of `aQTLjz5u…`: the code is identical, and the
  new program had 13 transactions, with no pool request, reopening or settlement alone in its transaction. The mint is read
  from each request, not fixed in our code: the 12 token changes of the new program, worked out again from the raw
  transactions apart from our code, are the index's, all in `3UMgqvv…` (Token-2022, 6 decimals). Two settled requests
  have the same outcome, seat and settling slot in upstream's explorer.
- Not seen on devnet yet: a `Settle` that logs `pqtlsn/unreleased` (both events so far came at a `Reopen`), and a failed
  transaction of this program.
