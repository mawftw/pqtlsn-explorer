# Plan

_Approved by the maintainer on 2026-12-12. `STATUS.md` says where we are; this file says where we go,
in what order, and how we know each step is done. Phase 2 is no longer part of this plan; the numbers are kept._

## Aim

Be of real use to pqtlsn and, through it, to dregg: work its author or its users would miss if it stopped.
The explorer is one part of that, not the whole.

We will know it works when:

1. upstream merges, or uses, something we made;
2. someone other than us relies on our data or our seat;
3. what we publish stays right through upstream's next redeploy, without a day of repair.

None of these is true yet. The stats page is public, and we know of no one using it.

## What we do not do

- Rebuild what upstream has: its explorer's response checks, its contradictions page, its escrow.
- Touch mainnet, real DREGG or anything of value, or describe DREGG as having value.
- Claim more than we measured. Every number names its source and date.

## Facts this plan rests on (checked 2026-12-12)

| Fact | Consequence |
|---|---|
| Devnet follows upstream's code, at new program ids and with new layouts | A redeploy needs a new decoder: prepare for it (1.4) |
| A builder needs to know which APIs work with pqtlsn | A measured list is useful (3) |
| pqtlsn's design asks a reader who needs more than one trust root to combine seats of different operators | A seat run by someone else is useful (5) |
| A seat can ask a fee of 0, and then needs devnet SOL but no test DREGG | We can start without asking anyone for tokens (5) |
| GitHub runs our hourly schedule rarely (three times by 2026-12-14) | The page is mostly as fresh as our last manual run (1.3) |

## Ways we could go, and the choice

- **A. Explorer only.** Safe and cheap, but upstream has a good explorer of its own.
- **B. A solid base, then outward (chosen).** Make what we publish dependable, then add what others can use: a table of
  APIs, then a service run by someone other than upstream. Each phase is useful if we stop after it.

## Phase 1: make what we have dependable

| # | Work | Done when |
|---|---|---|
| 1.1 | CI on every push: `cargo test`, type check, page build | A commit that breaks a test shows red on GitHub |
| 1.2 | Publish `index.db` vacuumed and out of WAL mode, as the last step after `stats` (opening it turns WAL back on); the archive too | Each file, downloaded alone into an empty folder, opens with `sqlite3 -readonly`; row counts are unchanged |
| 1.3 | Freshness. The page says when the chain was last read, separately from the last transaction, warns when that is over a day old, and shows how many transactions are still to be read. GitHub's schedule starts the workflow; where it fires rarely, the warning shows | A reader can tell "nothing happened" from "we stopped looking"; for seven days, the last read is under a day old or the warning shows |
| 1.4 | Redeploy drill, on a branch against upstream `main`: one page of steps (archive, pin, layouts, fixtures, program id), the mechanical ones scripted; seats counted per attempt, not per request; the silent event read from its new place in the wire crate; an upgrade at the same program id stops the run, and the index records which build each span of slots was decoded with | On a local validator running upstream `main`, a request whose first seat stays silent and whose second answers gives both seats the right row; a same-id upgrade is caught in a test |
| 1.5 | Correct what the stats mix up: first the fees table, whose prover column includes the returned bond; then an address used twice. (A `SETTLE` always ends a request in the program we read; opening it again is its own instruction, `REOPEN`, done in 1.4) | A test for each case fails before the change and passes after |
| 1.6 | Our own live page, never published: upstream's explorer covers it | Removed with the code only it used |
| 1.7 | Cut `STATUS.md` to the current state, next steps and open questions; the past is in git | Nothing in it describes finished work |

## Phase 3: which APIs can be notarized

A public table, with the JSON behind it: for each API, the post-quantum groups it completes, whether a full
notarization verified, the HTTP status, whether upstream's extractor finds the value a program would ask for, how
long it took, when, and from where. A verified receipt of "unauthorized" is not a usable API, and we had one.

- About 30 public endpoints that need no key, chosen for what a Solana program would ask: prices, package
  registries, weather, public records, time.
- The notary runs in the same process. The page says so: this shows that a server works with pqtlsn, and is
  not independent evidence of what the server said.
- One notarization per endpoint per run, at most weekly, and none where the API's terms forbid it.
- Results depend on where the run is (one exchange refused our location), so the location is a column.

Done when: the table is live, two runs a week apart agree or their differences are explained, and adding an API
is one line.

## Phase 4: the explorer's second layer

Only what a page that keeps nothing cannot show.

| # | Work | Done when |
|---|---|---|
| 4.1 | How closed requests concluded (fulfilled, unanswered, no answer, faulted). The ledger has what is needed, but our index drops the `WRITE` and `RELEASE` data, and the last two outcomes need the records' authentication checked as well. First a short trial | We note the outcomes of live requests, wait until they close, and rebuild the same outcomes from kept transactions alone. If that fails, we write down why and stop. The program now logs this itself (`pqtlsn/request`), so it is read from the event: done 2026-12-13 |
| 4.4 | What a prover spends on a request against what it is offered, over several provers (upstream's `docs/BUILDING.md` lists it as missing) | Each request answered for someone else shows its fee offered and paid, its bond, its fees and the rent held, checked against a count apart from our code: done 2026-12-13; devnet has had one such prover so far |
| 4.2 | History of the programs built on sol-pqtlsn: registry sentry, lockfile, escrow, feeds. Start with the sentry, the busiest (24 transactions on 2026-12-13, against 14 for the lockfile and none but the deployment for escrow and feeds) | Each program's actions are listed with ledger links, decoded only through upstream's crates. The sentry: done 2026-12-13 (its own index; escrow and feeds pinned and shown as not called since deployment). The lockfile: done 2026-12-13 (its own index, data fields generated from its documentation) |
| 4.3 | Owners seen across deployments, from the one archive we have (`6XuB9…`; no more are made) | An owner's row links its record in both: done 2026-12-13 (seat owners and requesters, from each index's successful creations) |

4.2 comes after the rest of this phase.

## Phase 5: an independent seat

The largest contribution here, and the only one with a duty attached: people may rely on it.

1. **Rehearse locally.** Local validator, our seat, our own requests. Measure one session's memory, traffic and
   time for the seat alone.
2. **Rehearse on devnet, on a rented server (never a machine at home)**, for an hour, answering only our own requests, with
   binaries built from the commit devnet documents, not `main`. Then close the seat. (Done 2026-12-14,
   `docs/DEVNET-TRIAL-COST.md`; the seat stays open, allowlisted, by the maintainer's decision.)
3. **Host it** (decision D2), sized from step 1: a service under its own user, keys readable by that user only,
   one open port, and an alert when it stops. Read upstream's "Backups, and what must never be restored" first:
   restoring an old key journal can break the seat's security.
4. **Tell people it exists**: address, key pin, servers it answers for, who runs it (the project's name, no
   personal details), and what we promise. On devnet that is best effort.
5. **Then a published notary** on the same host, an item on dregg's horizon map and in pqtlsn's docs.

Done when: the seat has been up 30 days, our own page shows its releases, and a request we did not make used it.

The host would also run the workflow trigger (1.3) and the `watch` recorder, which catches states that the
ledger does not log. Before its records reach the public index, it must drop changes from forks that did not
last, and keep two changes of one account in one slot.

## Always

- At the start of a session: upstream's commits, `sol/DEVNET.md`, our last workflow run.
- After a redeploy, the drill comes before any other work.
- Codex reviews each phase before it is called done.
- Security is part of each phase, not a later pass: a phase is done when `scripts/security-check.py` covers what it
  added, and says "all fine". Phase 1.4: new layouts go through the hostile-input tests; a silence hidden by a
  cut log is handled. Phase 3: what a server answers is hostile input, size and time are limited, and nothing of
  it is shown unescaped. Phase 4: the hostile-transaction tests for each new program. Phase 5: key file rights,
  open ports, updates, the backup rule and whether the seat answers, checked from outside.

## Order and size

Sizes are guesses, in working sessions.

| Order | Phase | Size | Needs from the maintainer |
|---|---|---|---|
| 1 | 1 (done but for 1.3's seven days) | 4 to 5 | nothing |
| 2 | 4.1 (done) | 1 to 2 | nothing |
| 3 | 3 | 2 | nothing |
| 4 | 5, steps 1 and 2 | 2 | a devnet wallet with faucet SOL |
| 5 | 5, steps 3 to 5 | 2, then upkeep | D2 |
| 6 | 4.2, 4.3 | 2 to 3 | nothing |

## Decisions

| | Question | Recommendation |
|---|---|---|
| D2 | Pay for a small server? | Decided 2026-12-13: a 4 GB ARM VPS runs our seat |
| D4 | Announce the project publicly? | After phase 3, when there is something for others to use |

## What could go wrong

| Risk | What we do |
|---|---|
| Devnet is redeployed in the middle of a phase | The drill (1.4); the old program's record ends there (decided 2026-12-12) |
| Upstream builds one of these itself | Stop ours and follow theirs, as we did with the explorer and the escrow |
| Our seat goes down or misbehaves | Best effort on devnet, stated in advance; our own page shows its silences like anyone's |
| Nobody uses any of it | After phases 3 and 5, check the three measures at the top; if none moved, rethink the project |
