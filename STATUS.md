# Status

_Last updated: 2026-12-12_

The current state, what is next, and what is open. What was done before is in git; the order of work is in
[`PLAN.md`](PLAN.md).

## Now

- The page, https://mawftw.github.io/pqtlsn-explorer/, reads sol-pqtlsn's devnet program `aQTLjz5u…`, built from upstream
  `1b44a7f` (upstream's `sol/DEVNET.md`; the deploy slot on the chain is 532390894). The decoder is pinned to that commit.
- Published 2026-12-12, read at 22:56 UTC: 201 transactions, 32 requests (25 released, 7 expired uncommitted), 8 seats. Two
  releases were missing, both on seat `45ZZ5UEY…`; both requests were reopened and another seat answered.
- Compared with upstream's explorer the same evening: requests `ELdVQyhV…` (reopened), `hMaJVDnZ…` (pool), `Hqk3UQLk…`
  and `9j1ENHH8…` (expired) have the same seat, fees, outcome and settling transaction in both.
- An earlier deployment, `6XuB9…`, stays published as it was, with its index. No more are archived (2026-12-12).
- Plan: 1.1, 1.2 and 1.4 are done; 1.5 and 1.7 too; 1.3 is in its seven-day check, to 2026-12-19. Next: hostile-data tests for the program's
  events, a larger `scripts/security-check.py`, Node 24, 1.6, and a review by Codex.

## How it stays current

GitHub's own hourly schedule has fired once so far (2026-12-12 16:04 UTC). A job on the maintainer's laptop starts the workflow at
login and every six hours while it is on; by hand it is `gh workflow run stats`. `scripts/security-check.py` runs on
Mondays and Thursdays (first run 2026-12-14) and at the start of a session.

## Known limits

- The conclusion of a released request (fulfilled, unanswered, no answer, faulted) is in the program's `pqtlsn/request`
  event, which the index does not read yet (plan 4.1).
- Two requests at one address are told apart by the `CloseRequest` between them. While that transaction is still `pending`
  they show as one.
- An attested seat's registration shows as `tag 37` to `tag 45`: twenty instructions so far.
- The fees table trusts that the parties of a settlement send each other nothing else in that transaction.
- A transaction read late sorts after those of its own slot.
- `backfill` stops paging at the first signature it has. A hole left before the `pending` table existed would not be
  found; the check would be to compare the endpoint's signature count with `tx`.
- `watch` keeps only the first of two changes of one account in one slot, and subscribes at `confirmed` without handling
  forks. The page does not use it.
- `docs/REDEPLOY.md` says which steps were rehearsed and what devnet has not shown yet.

## Open questions

- A host that stays up, for the watcher and later a seat: not chosen (plan 5, decision D2).
- If the index grows large, store each address once and point at it: the `ix.accounts` JSON is most of the file.
