# Status

_Last updated: 2026-12-13_

The current state, what is next, and what is open. What was done before is in git; the order of work is in
[`PLAN.md`](PLAN.md).

## Now

- The page, https://mawftw.github.io/pqtlsn-explorer/, reads sol-pqtlsn's devnet program `FHrPFENU…` (since 2026-12-13),
  built from upstream `1b44a7f` (upstream's `sol/DEVNET.md`; the deploy slot on the chain is 532480927). The decoder is
  pinned to that commit. Its DREGG test mint is `3UMgqvv…`; the one before, `aQTLjz5u…`, was closed and is not archived.
- Published 2026-12-13, read at 01:45 UTC (run 49052284082): 201 transactions, 32 requests (25 released, 7 expired uncommitted), 8 seats. Two
  releases were missing, both on seat `45ZZ5UEY…`; both requests were reopened and another seat answered.
- Compared with upstream's explorer the same evening: requests `ELdVQyhV…` (reopened), `hMaJVDnZ…` (pool), `Hqk3UQLk…`
  and `9j1ENHH8…` (expired) have the same seat, fees, outcome and settling transaction in both.
- An earlier deployment, `6XuB9…`, stays published as it was, with its index. No more are archived (2026-12-12).
- Plan: phase 1 is done but for 1.3's seven-day check (to 2026-12-19); Codex reviewed it on 2026-12-12 and what it found
  right is corrected. 4.1 is done (2026-12-13): the index keeps the program's request events, and the page says how each
  request concluded. On devnet so far 22 fulfilled, 1 unanswered, 1 without an answer, 1 sealed, 7 expired; the same
  numbers come from counting the events in the transactions' logs apart from our code. Next is 3.
- Phase 3 is published (2026-12-13, run 49058192676, measured 02:50 UTC on a GitHub runner): of 29 public APIs, 16 work
  end to end. 9 completed no probe (Eurostat, Statistics Netherlands, NOAA tides, Energinet, Federal Register, openFDA, GLEIF,
  Crossref, DataCite), 3 probes ran out of their 60 s (USGS, NOAA space weather, UK carbon intensity), and the NIST beacon's
  answer was "not HTTP/1.1": its receipt verified after 25 s with no response bytes in it, though it worked in the trial
  at 02:08. The list is
  `apis/apis.json`; the next run is the weekly one, Monday 05:07 UTC. Codex reviewed it before publishing; what it found is
  corrected or below.
- The executable of `FHrPFENU…` on the chain has SHA-256 `6b4de30e…` (2026-12-13), which we have not matched to a build of
  `1b44a7f`. Our `1b44a7f` decoder read all of its transactions and refused none (it checks each account's 8-byte magic);
  `security-check.py` reports it until a build is matched.
- The executable on the chain had the SHA-256 that upstream's `sol/DEVNET.md` gives for `1b44a7f` (checked 2026-12-12, and
  by `scripts/security-check.py` from now on).

## How it stays current

GitHub's own hourly schedule has fired once so far (2026-12-12 16:04 UTC). A job on the maintainer's laptop starts the workflow at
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

- A host that stays up, for the watcher and later a seat: not chosen (plan 5, decision D2).
- If the index grows large, store each address once and point at it: the `ix.accounts` JSON is most of the file.
