# Plan

_Approved by the maintainer on 2026-12-12. `STATUS.md` says where we are; this file says where we go,
in what order, and how we know each step is done._

## Aim

Be of real use to pqtlsn and, through it, to dregg: work its author or its users would miss if it stopped.
The explorer is one part of that, not the whole.

We will know it works when:

1. upstream merges, or uses, something we made;
2. someone other than us relies on our data or our seat;
3. what we publish stays right through upstream's next redeploy, without a day of repair.

None of these is true yet. The stats page is public, with known gaps (1.5), and we know of no one using it.

## What we do not do

- Rebuild what upstream has: its explorer's response checks, its contradictions page, its escrow.
- Touch mainnet, real DREGG or anything of value, or describe DREGG as having value.
- Claim more than we measured. Every number names its source and date.
- Send anything upstream without the maintainer's yes, each time.

## Facts this plan rests on (checked 2026-12-12)

| Fact | Consequence |
|---|---|
| Upstream `main` (f088620) has account and instruction layouts that devnet does not run yet | A redeploy will break our decoder again, and our seat statistics: the new `REOPEN` lets one request go through several seats, while we keep one seat per request. Prepare now (1.4) |
| `notarize` spends 46 to 64 s instead of 3 s on two CloudFront sites we measured | A small fix with a clear measurement (2) |
| Upstream's docs name only a few servers pqtlsn was run against | A measured list of APIs is new information (3) |
| Upstream keeps two devnet seats up, both its own; only one is reachable from the internet. Its own docs say a reading is as trustworthy as that one machine | A seat run by someone else is the missing piece (5) |
| A seat can ask a fee of 0, and then needs devnet SOL but no test DREGG | We can start without asking anyone for tokens (5) |
| Our GitHub schedule has never fired; only manual runs work | The page is only as fresh as our last manual run (1.3) |
| Our repository runs no tests in CI | A bad change can reach the public page (1.1) |
| The published `index.db` files are in WAL mode: downloaded alone, they do not open read-only (`sqlite3 -readonly`, Python `mode=ro`) unless the reader knows to add `immutable=1` | The open data is harder to use than we say (1.2) |
| The workflow notices a new program id, but not an upgrade at the same id, which upstream has done before | We could decode with the wrong layouts and not know (1.4) |

## Ways we could go, and the choice

- **A. Explorer only.** Safe and cheap. But upstream has its own explorer, and nobody asked for more of ours.
- **B. Upstream fixes only.** The most direct help. But it depends on one person's time to review, and leaves
  our published data to rot.
- **C. Solid base, then outward (chosen).** Make what we publish dependable, then help in order of cost: one
  small fix, then a table nobody has, then a service nobody else runs. Each phase is useful if we stop after it.

## Phase 1: make what we have dependable

| # | Work | Done when |
|---|---|---|
| 1.1 | CI on every push: `cargo test`, type check, page build | A commit that breaks a test shows red on GitHub |
| 1.2 | Publish `index.db` vacuumed and out of WAL mode, as the last step after `stats` (opening it turns WAL back on); the archive too | Each file, downloaded alone into an empty folder, opens with `sqlite3 -readonly`; row counts are unchanged |
| 1.3 | Freshness. The page says when the chain was last read, separately from the last transaction, warns when that is over a day old, and shows how many transactions are still to be read. Until we have a host, a job on the laptop starts the workflow whenever the laptop is on | A reader can tell "nothing happened" from "we stopped looking"; for seven days, the last read is under a day old or the warning shows |
| 1.4 | Redeploy drill, on a branch against upstream `main`: one page of steps (archive, pin, layouts, fixtures, program id), the mechanical ones scripted; seats counted per attempt, not per request; the silent event read from its new place in the wire crate; an upgrade at the same program id stops the run, and the index records which build each span of slots was decoded with | On a local validator running upstream `main`, a request whose first seat stays silent and whose second answers gives both seats the right row; a same-id upgrade is caught in a test |
| 1.5 | Correct what the stats mix up: first the fees table, whose prover column includes the returned bond; then a `SETTLE` that only reopens a request, and an address used twice | A test for each case fails before the change and passes after |
| 1.6 | Decide what happens to our own live page (decision D3) | Either removed with the code only it used, or published and working on devnet |
| 1.7 | Cut `STATUS.md` to the current state, next steps and open questions; the past is in git | Nothing in it describes finished work |

## Phase 2: the CloudFront delay

1. Reproduce it in a test: a local server that stays silent for MLKEM1024 and completes the hybrid group.
2. Fix it in our fork, as small as possible. The wait is the handshake's 20 s limit for a first byte, spent once
   per cipher suite. Proposal: give the group search its own, shorter limit. Skipping a group after one silent
   suite would be faster, but could miss a server that answers MLKEM1024 under another suite, so it is tried
   only if the short limit is not enough, and with a test for that server. Upstream's preference for pure
   MLKEM1024 stays.
3. Run upstream's own tests and checks, then repeat the two measurements before and after.
4. Show the maintainer the diff, the test and the pull request text. **Nothing is sent before decision D1.**

Done when: the test fails without the fix and passes with it; both sites start in under 15 s; servers that
prefer MLKEM1024 still get it; and the pull request is either open or deliberately kept back.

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
| 4.1 | How closed requests concluded (fulfilled, unanswered, no answer, faulted). The ledger has what is needed, but our index drops the `WRITE` and `RELEASE` data, and the last two outcomes need the records' authentication checked as well. First a short trial | We note the outcomes of live requests, wait until they close, and rebuild the same outcomes from kept transactions alone. If that fails, we write down why and stop |
| 4.2 | History of the programs built on sol-pqtlsn: registry sentry, lockfile, escrow, feeds. Start with the sentry, the busiest (30 transactions so far, against 5 to 18) | Each program's actions are listed with ledger links, decoded only through upstream's crates |
| 4.3 | Owners seen across deployments, from the one archive we have (`6XuB9…`; no more are made) | An owner's row links its record in both |

4.2 waits until one of these programs sees use beyond upstream's own test runs.

## Phase 5: an independent seat

The largest contribution here, and the only one with a duty attached: people may rely on it.

1. **Rehearse locally.** Local validator, our seat, our own requests. Measure one session's memory, traffic and
   time for the seat alone. Upstream's numbers are for prover and notary together.
2. **Rehearse on devnet, from the laptop**, for an hour, answering only our own requests, with
   binaries built from the commit devnet documents, not `main`. Then close the seat.
3. **Host it** (decision D2), sized from step 1: a service under its own user, keys readable by that user only,
   one open port, and an alert when it stops. Read upstream's "Backups, and what must never be restored" first:
   restoring an old key journal can break the seat's security.
4. **Tell people it exists**: address, key pin, servers it answers for, who runs it (the project's name, no
   personal details), and what we promise. On devnet that is best effort.
5. **Then a published notary** on the same host, the item dregg's horizon map and pqtlsn's docs both list.

Done when: the seat has been up 30 days, our own page shows its releases, and a request we did not make used it.

The host would also run the workflow trigger (1.3) and the `watch` recorder, which catches states that the
ledger does not log. Before its records reach the public index, it must drop changes from forks that did not
last, and keep two changes of one account in one slot.

## Always

- At the start of a session: upstream's commits, `sol/DEVNET.md`, replies to us, our last workflow run.
- After a redeploy, the drill comes before any other work.
- Codex reviews each phase before it is called done.
- Security is part of each phase, not a later pass: a phase is done when `scripts/security-check.py` covers what it
  added, and says "all fine". Phase 1.4: new layouts go through the hostile-input tests; a silence hidden by a
  cut log is handled. Phase 3: what a server answers is hostile input, size and time are limited, and nothing of
  it is shown unescaped. Phase 4: the hostile-transaction tests for each new program. Phase 5: key file rights,
  open ports, updates, the backup rule and whether the seat answers, checked from outside.
- Noticed, not planned: library documentation for embedding pqtlsn, checking upstream's release bytes from a
  GitHub runner, dregg's open node issues. Look again after phase 3.

## Order and size

Sizes are guesses, in working sessions.

| Order | Phase | Size | Needs from the maintainer |
|---|---|---|---|
| 1 | 1.1 to 1.3, and the fees table in 1.5 | 1 to 2 | nothing |
| 2 | 2 | 1 to 2 | D1 |
| 3 | 1.4, then the rest of 1.5 to 1.7 | 3 | D3 |
| 4 | 3 | 2 | nothing |
| 5 | 5, steps 1 and 2 | 2 | a devnet wallet with faucet SOL |
| 6 | 4.1 | 1 to 2 | nothing |
| 7 | 5, steps 3 to 5 | 2, then upkeep | D2 |
| 8 | 4.2, 4.3 | 2 to 3 | nothing |

## Decisions

| | Question | Recommendation |
|---|---|---|
| D1 | May we open the CloudFront pull request upstream? Today's rule is no contact | Yes, once the diff and its measurements are ready: it is shipped work, not a question |
| D2 | Pay for a small server? | Decide after phase 5 step 1, when we know the size it needs |
| D3 | Keep our own live page? | Remove it. It was never published, and upstream's explorer does this better |
| D4 | Announce the project publicly? | After phase 3, when there is something for others to use |

## What could go wrong

| Risk | What we do |
|---|---|
| Devnet is redeployed in the middle of a phase | The drill (1.4); the old program's record ends there (decided 2026-12-12) |
| Upstream fixes the delay first | Good: drop phase 2 and keep the measurement |
| Upstream does not answer a pull request | No chasing. The fix stays in our fork, and we go on |
| Upstream builds one of these itself | Stop ours and follow theirs, as we did with the explorer and the escrow |
| Our seat goes down or misbehaves | Best effort on devnet, stated in advance; our own page shows its silences like anyone's |
| Nobody uses any of it | After phases 2, 3 and 5, check the three measures at the top; if none moved, rethink the project |
