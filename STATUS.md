# Status

_Last updated: 2026-12-14_

The current state, what is next, and what is open. What was done before is in git; the order of work is in
[`PLAN.md`](PLAN.md).

## Now

- The page, https://mawftw.github.io/pqtlsn-explorer/, reads sol-pqtlsn's devnet program `FHrPFENU…` (since 2026-12-13),
  built from upstream `4b7a520` (upstream's `sol/DEVNET.md` since `1bac697`; the deploy slot on the chain is 532480927).
  The decoder is pinned to that commit. Its DREGG test mint is `3UMgqvv…`. The program before, `aQTLjz5u…`, was closed and
  is not archived.
- Published 2026-12-13 (run 49078394410, chain read at 06:47 UTC): 86 transactions, 9 requests, all fulfilled and settled,
  3 seats. The figures of the program before went with it: 201 transactions and 32 requests read at 01:45 UTC, two missing
  releases on seat `45ZZ5UEY…`, and the comparison with upstream's explorer that evening (requests `ELdVQyhV…`,
  `hMaJVDnZ…`, `Hqk3UQLk…` and `9j1ENHH8…` the same in both).
- An earlier deployment, `6XuB9…`, stays published as it was, with its index. No more are archived (2026-12-12).
  Plan 4.3 (2026-12-13): the page lists the keys that created seats or requests in both it and the current program,
  with the first transaction in each: two seat owners and one requester so far, the counts checked with `sqlite3` on both
  indexes apart from our code. Published since run 49078394410.
- Plan: phase 1 is done but for 1.3's seven-day check (to 2026-12-19); Codex reviewed it on 2026-12-12 and what it found
  right is corrected. 4.1 is done (2026-12-13): the index keeps the program's request events, and the page says how each
  request concluded. On the program before, 22 fulfilled, 1 unanswered, 1 without an answer, 1 sealed, 7 expired; the same
  numbers come from counting the events in the transactions' logs apart from our code. Next is 3.
- Phase 3 is published (2026-12-13, run 49058192676, measured 02:50 UTC on a GitHub runner): of 29 public APIs, 16 work
  end to end. 9 completed no probe (Eurostat, Statistics Netherlands, NOAA tides, Energinet, Federal Register, openFDA, GLEIF,
  Crossref, DataCite), 3 probes ran out of their 60 s (USGS, NOAA space weather, UK carbon intensity), and the NIST beacon's
  answer was "not HTTP/1.1": its receipt verified after 25 s with no response bytes in it, though it worked in the trial
  at 02:08. The list is
  `apis/apis.json`; the next run is the weekly one, Monday 05:07 UTC. Codex reviewed it before publishing; what it found is
  corrected or below.
- The executable on the chain has the SHA-256 that upstream's `sol/DEVNET.md` gives for `4b7a520`, `6b4de30e…`, 425,152
  bytes (checked 2026-12-13, and by `scripts/security-check.py` every run). From `1b44a7f` to `4b7a520` the program's code
  did not change and the wire crate only its addresses and comments; the generated layouts are the same, and the tests
  pass on `4b7a520`.
  Upstream's v0.1.0 pre-release (tag at `3700ee3`, 2026-12-13) has the same `sol/program` and `sol/wire` as `4b7a520`,
  and devnet still runs `FHrPFENU…` with that hash: the pin stays.
- Plan 4.2, the registry sentry (2026-12-13): its own index (`sentry.db`, published beside the page with its SHA-256),
  every instruction with the request it read and how that ended. On devnet so far 37 instructions in 24 transactions
  (Record 20, Track 13, Init 2, SetTerms 2), counted again from the ledger with a script apart from our code; all 20
  Records read a fulfilled request. Decoded through upstream's `pqtlsn-registry-sentry` at `4b7a520`; the names of its
  instructions come from upstream's own doc lines, checked against the program's dispatch by `scripts/gen-layouts.sh`.
  Escrow and feeds are pinned too (slot and SHA-256 on the chain) and listed as not called since deployment. Published by
  run 49078394410, and `security-check.py` finds the published index whole and the page's.
- Plan 4.2, the lockfile attestation `3APsKsVf…` (2026-12-13): its own index (`lockfile.db`), every instruction with the
  request it read and how that ended. On devnet so far 18 instructions in 14 transactions, the deployment included (Fill 12,
  Flag 2, Create, Post, Seal and Sweep 1 each), counted again from the ledger with a script apart from our code; every Fill,
  Flag and Sweep read a fulfilled request. Names, accounts and data fields come from upstream's own doc lines at `4b7a520`
  (`scripts/gen-lockfile-layouts.py`, tested on broken copies by `scripts/test-gen-layouts.py`), checked against the
  program's dispatch; a Create's terms are read by `pqtlsn-lockfile-attestation`'s `Terms::parse`, a reading's position by
  the sentry crate's `at_of`. Deploy slot 532481451 and SHA-256 `58ccd857…` measured on the chain, as `sol/DEVNET.md` gives
  them. Published by run 49080956739; `security-check.py` finds the published `lockfile.db` whole.
- Known limits of both indexes (from Codex's review, 2026-12-13, left as they are): a failed instruction with no data at
  all is not listed (its transaction is counted); and if one transaction reads a request, closes it and creates one at
  the same address again, the reading links the new one. Neither has happened on devnet.
- Phase 5, step 1 is done (2026-12-13): one seat of ours on a local validator, measured alone: `docs/SEAT-REHEARSAL.md`.
  Step 2 (devnet) runs on a rented server, never on a machine at home. The server (rented 2026-12-13) is set up and
  checked by `security-check.py`'s new `server` part (key-only SSH with no forwarding, only ports 22 and 47910, the seat's
  keys under a user of their own, the release's binaries); its two services are written and not started. Its payer key
  `6TmpV1kg…` has its DREGG account (transaction `26fdJb48…`, 2026-12-13). Step 2 ran on 2026-12-14: seat
  `CXcsHmKy51q5UvSQw15ZUBxx3zeSYFNE5ofMHLwrLSiw` created (transaction `Vf9KBRGp…`, 0.0224 SOL of rent), served from that
  server with fees 0 to one prover of ours on a second, short-lived server in another data center. Eight requests
  (Frankfurter, the npm registry, OSV; one under the response check), one at a time: all eight fulfilled, settled and
  closed, 0.000202 SOL in fees for both sides; sessions 17.9-38.4 s; the seat's memory peaked at 902 MiB (1,377 MiB booked
  under the check), the server's at 1,214 of 3,805 MiB; no error in either service's log. A prover key the seat does not
  list was refused at admission. The seat stays up, serving only that listed key. It starts on boot, and the server watches
  itself with upstream's read-only `pqtlsn-sol status` every five minutes, as a user that reads no key, writing a line to
  a log on the server when the verdict changes (addresses masked), plus an hourly check of the host (reboot needed,
  services, firewall, disk). Its release key lasts about four weeks at today's slot rate; `seat rotate` renews it. `security-check.py server` also checks the socket the
  seat and its signer share (a group of the two, 0660).
- Two measurements published 2026-12-14: [`docs/DEVNET-TRIAL-COST.md`](docs/DEVNET-TRIAL-COST.md), what those eight
  requests cost each side, every fee linked to its transaction; and [`docs/REPRODUCIBLE-BUILD.md`](docs/REPRODUCIBLE-BUILD.md),
  upstream v0.1.0's four Linux binaries rebuilt by its own recipe, byte for byte the release's (x86_64 without network).
- Closed seats are marked closed on the Seats table, with the close's slot and transaction (`2YTP…`, from the next run).

## How it stays current

GitHub's own hourly schedule has fired three times so far (2026-12-12 16:04, 2026-12-13 06:37 and 22:15 UTC). A job on the maintainer's laptop starts the workflow at
login and every six hours while it is on; by hand it is `gh workflow run stats`. `scripts/security-check.py` runs on
Mondays and Thursdays (first run 2026-12-14) and at the start of a session.

## Known limits

- How a request concluded is what the program logged (`pqtlsn/request`), not our own opening of its response. The index
  keeps of it the state, the code, the request, the seat, the prover and the first answer (not shown), and leaves out the
  response count, the kind of the answer and the commitments.
- Two requests at one address are told apart by the `CloseRequest` between them. While that transaction is still `pending`
  they show as one.
- An attested seat's instructions are named, but their accounts are not (`account_0`, ...): the wire crate's generated lists
  leave them out.
- Token and SOL amounts are whole-transaction balance changes. A settlement whose escrow moved for another reason in the
  same transaction is left out of the fees; a cost shared by several requests is split evenly between them. The fees table
  trusts that the parties of a settlement send each other nothing else in that transaction. It leaves out an account named
  for two roles, which whoever settles can bring about for a role that is paid nothing; a prover's own rows do not depend on it.
- Net SOL is fees and the rent in the request's accounts, followed account by account. SOL a party moved anywhere else is not
  counted, nor is an account that was funded outside the program's own transactions. Who funded an account is read from whose
  balance fell: where the transaction's payer and the account's party both spent SOL, it is taken to be the party. An account
  closed and funded again within one transaction stays with whoever funded it first.
- What a prover was paid is upstream's rule (`account::payout`) applied to the logged outcome, not a measurement. On devnet's
  seven such requests it equals what the prover's token account gained over its commitment and the settlement (2026-12-13).
- A prover's cost here is what the chain shows: fees, bond and rent. Its machine, traffic and session time are not on it. The
  fee's token has no price on devnet, so what is paid is not set against what is spent.
- An uploaded buffer that no request took is in no request's costs, unless one at the same address was taken later. One closed
  only after its request's address was used again goes to the later request.
- `backfill` stops paging at the first page with a signature it has. It does not start while the endpoint lacks a
  transaction that an older version of the index kept and that must be read again. A hole left before the `pending` table existed would not be
  found; the check would be to compare the endpoint's signature count with `tx`.
- `watch` keeps only the first of two changes of one account in one slot, and subscribes at `confirmed` without handling
  forks. The page does not use it.
- `docs/REDEPLOY.md` says which steps were rehearsed and what devnet has not shown yet.
- The API table tests upstream's command line client with the notary in the same process, and judges the answer with the
  chain's limits and upstream's extractor. It is not a request through the chain: the chain's client may choose another group
  or suite, and the program also refuses a stream that ends with an alert other than `close_notify`, which we do not check.
- One probe or notarization is tried per API and week. "No probe completed" does not tell a server without post-quantum groups
  from one that did not answer or refused the front page; a probe's 60 s covers all nine connections.
- If `apis.json` on the site is ever answered 404, the next weekly run starts a new history. A published table that cannot be
  read stops the hourly run, as the index does, rather than vanish.
- Commits are dated in UTC since 2026-12-13 02:27 UTC (hooks and `security-check.py`); the check goes by each commit's own
  committer time, so a commit given an earlier time on purpose would pass it. Earlier history keeps its time zone.
- Four advisories in upstream's notary crates (`rsa`, `crypto-bigint`, `curve25519-dalek` 4.1.3) are judged in
  `security-check.py`: we use them to verify public signatures only. GitHub's alert for `rsa` stays open.

## Open questions

- A host that stays up, for the watcher and later a seat: a server was rented for the seat on 2026-12-13 (plan 5,
  decision D2); whether the watcher moves there too is open.
- If the index grows large, store each address once and point at it: the `ix.accounts` JSON is most of the file.
