# Status

_Last updated: 2026-12-12_

## Now: following `aQTLjz5u…`

Newer than everything below. Devnet was redeployed twice on 2026-12-12; the program that runs since 21:01 UTC is
`aQTLjz5u…`, built from `1b44a7f` (upstream's `sol/DEVNET.md`, and the chain's deploy slot 532390894). `GV2f…` and
`4K4rD8YT…` are closed and not archived (decided 2026-12-12); `scripts/archive.sh` is gone, the page of `6XuB9…` stays.

- The branch `next-layouts` is merged and the pin is `1b44a7f`. `CreateRequest` lost its shape byte and gained `answer`,
  `suite` and `recipient`. The request's magic is `PQSLREQF` at `0e45890` too, with another layout: the magic does not
  tell these builds apart, the pin must.
- Upstream renamed the event `pqtlsn/silent` to `pqtlsn/unreleased`, and so did we, in the index (table `unreleased`),
  `stats.json` and the page. With the old name two tests fail; without them every such seat would have shown no fault.
- Read locally on 2026-12-12 at 22:41 UTC: 201 transactions, 32 requests (25 released, 7 expired uncommitted), 8 seats.
  Seat `45ZZ5UEY…` did not release twice; both requests were reopened and another seat answered.
- Compared with upstream's explorer the same evening: requests `ELdVQyhV…` (reopened), `hMaJVDnZ…` (pool), `Hqk3UQLk…`
  and `9j1ENHH8…` (expired) have the same seat, fees, outcome and settling transaction there. Its page of seat
  `45ZZ5UEY…` says "0 missing releases logged against it", for it does not look at a `Reopen`; its page of the request
  names the event, as we do.
- Twenty instructions show as `tag 37` to `tag 45`: an attested seat's registration, which upstream's generated list of
  tags does not name. `pqtlsn/request` events are still not read (PLAN.md 4.1).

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
- `backfill` binary: reads every transaction that called the program (`getSignaturesForAddress`, then
  `getTransaction`, oldest first, retrying on HTTP 429), names each program instruction and its accounts from
  `indexer/layouts.json` (generated from the wire crate by `scripts/gen-layouts.sh`, retired `CreateRequest`
  tags included), and appends one JSON line per instruction; a rerun only adds new transactions. On devnet:
  457 transactions, 447 program instructions, 50 requests rebuilt from the ledger though only 1 request
  account still exists. 36 ran the self-proved path to the end, 6 the pool path (with `Claim`), 2 were
  sealed and never released (seat silent), 2 settled without a commit, 1 went through a fact.

- 2026-12-11: the index is one SQLite file (`indexer/src/db.rs`): transactions, program instructions,
  token balance changes, decoded account changes, and raw bytes only for each account's last version.
  `backfill --db` and `watch --db` write it; `stats` reads it. On devnet: 469 transactions, 51 requests
  (45 proved and released, 4 settled without a proof, 2 sealed and never released), 8 seats with their
  release rate, fees paid at settlement by role. About 0.9 KB per transaction (434 KB in all).

- 2026-12-11: each transaction also keeps its fee payer, fee, compute units and the payer's whole SOL
  change, and `stats` prints what a request cost each party: upstream's `BUILDING.md` lists "a measured
  picture of what a prover spends per request against what it is offered" as missing. On devnet (634
  transactions, 77 requests): a pool prover took 5.6 transactions per request, 0.000028 SOL in fees and
  -0.000484 SOL net with rent, and was paid on average 2,070 test DREGG; a requester proving itself took
  6.7 transactions and -0.000958 SOL net. `OPEN` (about 462k compute units) and `RELEASE` (about 219k) are
  the heavy steps. The repository is public, under MIT or Apache-2.0 like upstream.

- 2026-12-11: stats page `web/stats.html` (dregg palette, light and dark, checked at phone width) draws
  `stats --json`: outcomes, seat release rates, cost per party, compute units per step, fees, volume. Every
  address links to the Solana explorer. The workflow `.github/workflows/stats.yml` (manual trigger only for
  now) rebuilds it on GitHub Actions, keeping the index in the Actions cache.
- 2026-12-11: published at https://mawftw.github.io/pqtlsn-explorer/, meant to be rebuilt hourly (see the
  checkpoint below: the schedule has not fired yet). The Pages build holds
  only the stats page (no wasm), and the workflow refuses to publish a build that contains a local path.
  `scripts/build-wasm.sh` remaps source paths, which the compiler otherwise embeds in the wasm.

- 2026-12-11, robustness: `backfill` keeps only `finalized` transactions; transaction reading moved to
  `indexer/src/ledger.rs` and is tested on four real devnet transactions (`indexer/tests/fixtures/`); the
  stats queries are tested on a small in-memory index (10 tests in all). The workflow publishes `index.db`
  beside the page (open data) and starts from it when the Actions cache is gone, and it fails with a clear
  error when upstream's `sol/DEVNET.md` names a devnet program other than `PROGRAM`.

- 2026-12-11: CreateRequest terms (URL, server, mode, fees, deadline) are decoded with the wire crate's
  `ix::CreateRequest::parse` and kept in `ix.fields`; retired CreateRequest tags (30, 42) are not decoded
  (their layout is not copied by hand) and keep `{}`. An older index gets the column on open, and `backfill`
  reads those transactions again once. The stats page lists the newest 200 requests with what was asked,
  the outcome, the seat fee, and links to the transactions that created and settled each.

- 2026-12-11: each seat row on the stats page has a 30-day strip, one square a day by the day a request
  settled: every sealed request released, at least one left silent, or none (`stats` section `seat_days`).

- 2026-12-11, review fixes (an independent review of the whole repo; findings checked against upstream's
  program and devnet data before fixing):
  - The publish guard scans only the files we build, not `stats.json` or `index.db`: anyone can create a
    request for a URL with `/home/` in it, which would have stopped publishing for good.
  - The CI saves the index even when `backfill` fails midway; `rpc::call` also retries HTTP 5xx and dropped
    connections.
  - A finalized signature the endpoint does not return goes to a `pending` table and is read again on the
    next run, instead of being skipped for good (a missed SETTLE would have left a request open forever).
  - A failing CREATE_SEAT (anyone can send one naming any seat) no longer doubles a seat's counts or changes
    its owner; costs count failed transactions only for requests that exist.
  - "Seat silent" now comes from the program's own `pqtlsn/silent` event (table `silent`; its tag is read
    from upstream's program source by `scripts/gen-layouts.sh`), not from "sealed and never released": a
    fact never posted or a retired layout is not the seat's fault. An older index reads its settlements
    again once (`PRAGMA user_version` 1). Devnet numbers did not change (2 silent, both with the event).

- 2026-12-11, second review (Codex, gpt-6.2-astra), checked against upstream's program and explorer:
  - Compute units per step are measured only on transactions that hold that step alone: 27 transactions
    bundle RELEASE and OPEN, and each step used to get the pair's total. Corrected: `RELEASE` is about 70k
    and `OPEN` about 381k, not 219k and 462k as written above.
  - Outcomes use the words of upstream's explorer (`stateWords`): "released: the seat released the key",
    "expired: the seat stayed silent", "expired without a release". "Proved" was too strong: a released
    request is opened later to fulfilled, unanswered, no answer or faulted, which the ledger does not log.
    The headline share is of settled requests, not of all.
  - Request URLs stay on the page as plain text, as upstream's explorer shows them.
  - The cost table's requester is CreateRequest's `requester`, not its `payer`: a sponsor can pay
    (1 request on devnet).
  - On a cache miss the workflow starts from the published index; it starts the history over only when
    nothing of this program is published (404, or another program). A page or file that cannot be read,
    a database that fails `integrity_check`, or one with fewer transactions than the page stops the run.

## Upstream on 2026-12-10

- 62 commits in one day. Upstream now has its own explorer (`explorer/`, `docs/EXPLORER.md`, live at
  emberian.github.io/pqtlsn/sol/explorer/) and a two-sided escrow (`sol/escrow`, `docs/ESCROW.md`), and is
  deployed on devnet (`sol/DEVNET.md`). Our original two projects now exist upstream; see `CLAUDE.md` for the
  new focus.
- emberian/pqtlsn#1 (the demo's missing `close_buffer`) is fixed upstream by `close_settled` (251d806); the
  issue has no reply and is still open.

## Checkpoint 2026-12-11, 16:00 UTC

- **Our side.** `main` is clean and pushed; the last eight workflow runs all succeeded. But every run so far
  was started by hand: the hourly `schedule` (added in c1038e0, 07:46 UTC) has not fired once in eight
  hours. The page is still current only because devnet had no sol-pqtlsn transaction after 08:18 UTC.
  Changed the expression to `41 * * * *` (16:10 UTC) so GitHub registers the schedule again.
  **First thing next session:** `gh run list --event schedule`. If still no run, disable and re-enable the
  workflow (`gh workflow disable stats`, then `enable`).
- **Devnet.** Unchanged: sol-pqtlsn is still the build of `c93de48`, last deployed at slot 531819344
  (06:53 UTC); 92 requests, 37 seats, 746 transactions.
- **Upstream `main`**, 7 commits after 5add477, up to a77ef76 (12:32 UTC), none deployed:
  - the Solana crates moved into the `sol` workspace (`crates/pqtlsn-sol-wire` is now `sol/wire`, be439d1);
  - the notary's crates no longer reach sol-pqtlsn (4a5eba3); the statement is `pqtlsn/statement` v1,
    355 bytes (was 482), so `COMMIT` data is 360 bytes (was 487); a new context hash binds program, seat
    genesis, request and submitter, and upstream's explorer recomputes it;
  - the CLI split in two (a77ef76): `pqtlsn` is the notary alone, `pqtlsn-sol` is everything Solana
    (`ask`, `request`, `seat`, `prover`, `escrow`, `feeds`, `lockfile`, `sentry`, `consumer`); sentry
    and consumer have new magics (`PQRSNTR2`, `PQSLCON7`);
  - the seat relay is back without WebRTC (0d3ad2f).
  - `docs/BUILDING.md`'s missing list for an explorer and for provers is unchanged.
  - For our pin: the main-branch wire crate reads devnet's 487-byte `COMMIT`s no longer, so the pin stays
    at 9152265 until devnet is redeployed from main; then bump it (the crate's path moved, its name did not).
- **emberian/pqtlsn#1** (ours) is still open with no reply. The new client's `finish.rs` says the prover
  closes its own buffer, which is what the issue asked for.
- **Elsewhere.** Only `dregg-winter-workshop` (panzk sem_vm, dsig-binfield) and `dsig-v2` moved; nothing
  else on Solana.

## Hardening, 2026-12-12

- Fonts are served from the site (Fontsource packages, OFL-1.1, Latin only), not Google Fonts: the page
  makes no request to another host. The archive's page loses its Google Fonts links too (system fonts).
- The workflow grants `contents: read` to all jobs and `pages`/`id-token: write` only to the deploy job,
  and every action is pinned to a commit SHA (the tag in a comment). Bump the SHAs by hand.

## Provers, 2026-12-12

- `stats` section `provers` and a "Provers" table: per prover (the `COMMIT` submitter), its requests, how
  many it asked itself, how many the seat released, the prover fee it was offered (others' requests only),
  and per request the SOL it paid (transactions, fees, net with rent, compute units). Tested
  (`provers_count_their_requests_and_what_they_paid`). Who is a request's prover and requester is now one
  view each (`prover_of`, `requester_of`), shared with the cost table.
- Not shown: what a prover was paid. A self-proving requester's token account is payer and payee, and a
  pool prover's bond comes back with its fee, so the settlement's token change is not the fee. The SETTLE's
  outcome and the bond (`rq::bond`, in the request account) would split them; the ledger alone does not.
- Devnet now: 4 provers. Three prove only their own requests; `9jCY…YZcn` proved 2 others' requests,
  offered 2,000 test DREGG each. The archive: 8 provers, the same `9jCY…` the only one serving others (12).

## Seats by owner, 2026-12-12

- `stats` section `owners` and a "Seats by owner" table on the page: per owner key (the account that
  created the seat, from a successful `CreateSeat`), its seats, how many answered a request, and their
  combined released / answered. The page says what it cannot: one operator may hold several keys, so
  different owners do not prove different operators. Tested (`owners_group_their_seats_and_the_seats_record`).
- Devnet now: 13 seats, 5 owners; one owner (`HM8C…THS1`) holds 9 seats, 6 of them answered, 6 of 6
  released. The archive: 37 seats, 27 owners, two hold 5 each and never answered.
- Seen across the two deployments: owners `4L2m…RwBo` and `CKtG…4yRu` ran seats on both; `4zrxtw…` is
  upstream's deployer key (`sol/DEVNET.md`). Linking owners across deployments is possible from the archive;
  not shown yet.

## Followed the redeploy, 2026-12-12

- The old deployment (`6XuB9…`) is frozen under `web/public/archive/6XuB9…/`: its index read to the
  program's last transaction (747, the close at 16:51 UTC), its `stats.json`, and the page as it was built,
  with a note saying it is an archive. The stats page links it from its footer.
- Pinned upstream `9846e74`, the deployed build. The wire crate moved to `sol/wire` and reads only the
  current layouts, so the decoder lost its retired request and seat layouts, the retired CreateRequest
  tags, and the fact steps (`POST_FACT`, `FACT_RELEASE`); `scripts/gen-layouts.sh` runs in upstream's
  `sol` workspace.
- The ledger test fixtures are now five transactions of the new program (settle, settle with a silent
  seat, create, the deploy that only mentions the program, a failed one). 12 tests pass.
- The workflow reads `GV2fcX…`. A first local backfill of it: 158 transactions, 29 requests (28 released,
  1 seat silent), 13 seats.

## Checkpoint 2026-12-12, 01:00 UTC

- **The hourly schedule still never fired**, nine hours after the new expression: every run is still a
  manual one. Not yet disabled and re-enabled (see Next: do it with the redeploy work below, or the first
  scheduled run only stops at the program-id check).
- **Devnet was redeployed at new ids** (upstream 210d2ed, 2026-12-11 16:57-16:59 UTC), all built from
  `9846e74`: sol-pqtlsn is now `GV2fcXGfYYjG7nfPVyQz5EHHRdMXstRqwWJTjTEkZjA3` (request `PQSLREQD`, seat
  `PQSLSEA2`, statement v1, release v3); the old ids, ours `6XuB9…` included, are closed. The old program's
  last transaction is 16:51 UTC (747 signatures); the new one had 158 signatures by 18:43 UTC. The core
  programs of `210d2ed`, `13b23d5` and `31013b6` are byte for byte `9846e74`'s; only the consumer was
  upgraded in place (18:33 UTC).
- **So our page now shows a closed deployment.** Its numbers are still right for that deployment, and our
  `index.db` is now the only kept record of it (87 of its 92 requests were closed and are gone; the 82
  accounts left can no longer change).
- **Pin.** Bump the wire crate to `9846e74`, the deployed build, not `main`: e704d04 ("attribution", after the
  deploy) changes `sol/wire` account and instruction layouts again, not deployed.
- **Upstream since a77ef76** (19 commits, to c8da7fb): the redeploy; audit fixes on the notary and sol sides;
  "attribution" rounds 1-3 (the seat endorses an atomic Commit; reopen; pool template buffer), not deployed;
  attested seats in the registry sentry and lockfile watchtower; explorer tests replay recorded devnet tapes.
  BUILDING's missing list for an explorer and for provers is unchanged.
- emberian/pqtlsn#1 still open, no reply. Elsewhere only `dregg-winter-workshop` moved.

## Ways to help beyond the explorer, researched 2026-12-12

Nothing here was sent upstream. Read: the issues and pull requests of nine emberian repositories, pqtlsn's
`docs/`, and its CI. Built and run: upstream `main` at f088620.

**How upstream takes help.** pqtlsn's `docs/BUILDING.md` ("Reporting a bug") asks for an issue with the commit,
the command and what was seen, and says a failing test is the most useful report. In dregg, outside pull
requests with tests or measurements do land, some as cherry-picks with the author kept while the pull request
shows as closed unmerged (dregg #72). pqtlsn has had no outside pull request; its one open issue is ours.

**A finding we can reproduce: `notarize` is slow to start on servers behind CloudFront.** Its default,
`--group auto`, first tries MLKEM1024 under each of three cipher suites. The CloudFront servers below do not
refuse that group at once: they stay silent for 10 to 20 s, then alert or let the read time out. OpenSSL 3.6.2
offering only MLKEM1024 to aws.amazon.com got no answer within 12 s either, so the silence is the server's;
trying the same group three times is the client's.

| URL | `--group auto` (default) | `--group hybrid` |
|---|---|---|
| `https://aws.amazon.com/robots.txt` | 64 s, 63 s (an earlier run: 54 s) | 3 s, 3 s |
| `https://api.bybit.com/v5/market/time` | 47 s, 46 s | 3 s, 3 s |

`probe` takes 100 s on aws.amazon.com and prints nothing until it ends. One CloudFront name
(`d111111abcdef8.cloudfront.net`) answered at once, so not every one is slow. In the code: `choose_group`,
`crates/pqtlsn-cli/src/notarize.rs`. The Solana client passes `Options::default()` (`sol/client/src/answer.rs`),
so it should wait too; that is read from the code, not run. Possible fixes: try the hybrid group first, or
leave a group after its first timeout. Which one is upstream's call: pure MLKEM1024 first looks deliberate.

**Public APIs that work.** With the notary in the same process (a demonstration, no independent seat), ten of
eleven public URLs notarized and verified in 3 to 5 s: kraken, coinbase, npm, PyPI, crates.io, hermes.pyth.network
(whose answer was "unauthorized"), weather.gov, federalreserve.gov, coingecko, osv.dev. api.github.com and
api.open-meteo.com complete no post-quantum group.

**pqtlsn's CI** failed on seven commits on 2026-12-11 and 12 and is green again at f088620; nothing to fix.

**Ranked, for the maintainer to choose:**

1. Report the CloudFront delay, or send a fix with a test. Small, measured, useful to anyone asking such an API.
2. A table of which public APIs can be notarized, re-measured on a schedule. Upstream names only a few servers.
3. An independent seat or a published notary: what upstream asks for most plainly, but it needs a host that
   stays up. Upstream measured 1.39 GB at peak for prover and notary together; a seat alone is not measured here.
4. dregg's open issues: mostly deep node work in a large Lean and Rust code base; not a first step for us.

## Plan step 1: a dependable base, 2026-12-12

- `.github/workflows/ci.yml` runs the tests, the type check and the page build on every push and pull request.
  The publishing workflow also runs the tests before it reads the chain.
- `index.db` is published through `VACUUM INTO`: compact and out of WAL mode, so it opens read-only on its own.
  The archive's file was converted the same way; its SQL dump is identical before and after.
- The page says when the chain was last read (table `last_read`, set by `backfill` once a run is complete),
  apart from its newest transaction. It warns when that is over a day old, or when known transactions are still
  `pending`.
- Fees: a pool prover's returned bond has its own row. The bond is measured from what the escrow took in at
  `CLAIM`, not recomputed from the terms. Devnet: provers were paid 4,000 test DREGG in fees for 2 requests and
  got 315 of bond back. The archive's table had 630 of bonds inside its 18,630; its page carries a correction.

## Security check, 2026-12-12

Checked: the whole git history (210 file versions, all messages) for keys and personal data; npm and crate
advisories; GitHub's settings; the workflows; the page in a browser with hostile data; the parser and the
statistics with hostile transactions. Found and fixed:

- **One transaction could have stopped the page.** Anyone may settle a request, and the program checks a role's
  token account only when it pays it. A stranger could name its own account and move a worthless token of its
  own into it beside the settlement: in the fees table as a payment, and with large amounts an integer
  overflow that failed `stats` on every later run. A settlement now counts only in the mint it names, and only if its
  accounts gained exactly what its escrow paid out. Neither deployment's numbers change: nobody had done it.
- **SQLite** (RUSTSEC-2026-0459, reading uninitialized memory from a crafted file): `rusqlite` 0.37 to 0.44.
- **The page** now has a content security policy: it runs and loads only its own files. Markup in chain data
  was already shown as plain text; the policy is a second barrier.
- **Workflows**: no token left in the checkout, no install scripts from npm, time limits. A flood of
  transactions is read for an hour per run and continued in the next.
- The network test failed once under load (its fake server closed with the request half read); fixed.

Clean: no secret or personal data in the history, no npm advisory, no repository secrets, deploy keys, webhooks
or other collaborators, read-only default token for workflows.

Known and open:

- A settlement's log can be cut short (10 KB per transaction) by noise in the same transaction, which would hide
  the program's `pqtlsn/silent` event, and so a seat's silence. Handle it with the seat work in PLAN 1.4.

Turned on for the repository the same day, with the maintainer's approval: secret scanning and push protection,
dependency alerts, private vulnerability reports, approval before an outsider's pull request runs a workflow,
and a ruleset on `main` against deletion and force-pushes.

`scripts/security-check.py` checks all of this again, plus who has access, what outsiders sent, the last workflow
runs, the published page, upstream's devnet program id, and known advisories for every locked crate and npm
package. It is read-only and exits 1 when something needs a look. Tried against an old lock file, a broken login
and all-bad answers: it reported each. The maintainer does not want to follow alerts: a scheduled
Claude task on the maintainer's laptop runs the script on Mondays and Thursdays, fixes what it can in this
repository, and speaks up only when it needs a decision. It has not run yet (first run 2026-12-14).

The script grows with the project: it finds workflows, lock files and published pages by itself, and reports a new
folder, a new kind of dependency file, a strange dependency source or anything of ours that listens on the network.
Tried on a copy with each of these added: all reported. The rule is in CLAUDE.md, the work per phase in PLAN.md.

## Plan phase 2: the CloudFront delay, 2026-12-12

**Works, not sent.** Upstream's `main` moved while we measured (below): it does not compile now, and our commit
conflicts with it in all three files, though the delay is still in its code. When `main` is green again: adapt the
commit, test and measure again, run `cargo fmt` and `clippy`, show the maintainer, and then decision D1. The fix is one local commit on top of upstream f088620, in the
gitignored clone `reference/pqtlsn-fix` (branch `probe-first-byte`, pushing disabled); the pull request's text and
diff are in the gitignored `notes/`. A new `Timing::server_hello` bounds the wait for a server's first byte after
the ClientHello: 3 s while `choose_group` searches, 20 s in a session as before.

- aws.amazon.com and api.bybit.com: 53 to 64 s before; after, 12 to 13 s in 52 of 56 runs. The other four took 18
  to 122 s and were not traced. In two slow runs that were traced, with an earlier form of the fix, the time went
  into opening the TCP connection; connections to unrelated hosts from this line are slow at times too.
- Servers that answer are as fast as before; www.google.com and api.osv.dev still get MLKEM1024.
- The new test fails without the fix (23 s) and passes with it (3 s), 32 times out of 32 with 8 at once.
- Codex reviewed the first form and found that it shortened every read of a probe, not only the first; the final
  form does not. Codex has not seen the final form.
- Not run: `cargo fmt` and `clippy`, which upstream's CI requires. Neither is installed for this toolchain.
- The cost: a server that takes over 3 s to begin its answer is passed over for that group.

**Upstream, 0e45890 (2026-12-12 04:52 UTC):** 272 files, committed as "not compiling", CI red. For us:

- Its message says devnet must be redeployed and waits for the owner. The request magic becomes `PQSLREQF`, with a
  longer head. So plan step 1.4, the redeploy drill, is now the urgent one.
- The program will log a `pqtlsn/request` event when a request concludes and when it settles (state, code, seat,
  submitter, slot, first value). That is most of what plan step 4.1 wanted to work out, for requests after the
  redeploy; older ones still need it. Read from the code, not run.
- `sol/DEVNET.md` is unchanged: the deployment we read is still the current one. No answer on issue 1.

## 2026-12-12, plan step 1.4: ready for the redeploy

- On `main` and published: `backfill` stops when another build is deployed at the same program id; each seat's record
  counts attempts, not requests; a settlement whose log was cut is marked; `scripts/archive.sh`; the steps in
  [`docs/REDEPLOY.md`](docs/REDEPLOY.md), which also says what was rehearsed and what was not.
- On the branch `next-layouts`, not to be merged before the redeploy: the decoder for upstream's `0e45890`. Checked
  on the transactions of upstream's own program, run by its own test (a silent seat, a `Reopen`, a second seat that
  answers): both seats, the outcomes and every amount agree. The plan asked for a local validator with a real
  prover and seat; that waits for an upstream commit that compiles.
- When upstream's `main` moves again before the redeploy, the branch follows it.
- Codex reviewed both. Fixed, each with a test: the upgrade check could be passed by two upgrades between runs or by
  an endpoint that lagged (it now stops at the upgrade's own transaction); anyone could make a request appear by
  writing a buffer for any address; two settlements in one transaction counted a bond twice; the workflow could cache an
  unchecked index. No published number was affected.
- Left, known: a lapsed claim's `SETTLE` counts as a settlement and a reused address merges two requests (both 1.5);
  the fees table trusts that the parties of a settlement send each other nothing else in that transaction; a
  transaction read late sorts after those of its own slot.

## Next

The full plan, in order and with what "done" means for each step, is in [`PLAN.md`](PLAN.md).
Done so far: 1.1, 1.2, 1.5's fees table, and 1.3 (its seven-day check runs to 2026-12-19). A job on the
maintainer's laptop starts the workflow at login and every six hours while it is on; remove it once GitHub's
schedule works or a host does it. Phase 2 waits for upstream's `main` to compile. 1.4 is done but for its
run with a real prover. Next: the rest of 1.5, then 1.6 and 1.7. Below are the details the plan refers to.

0. Check that a scheduled run of the workflow lands. As of 2026-12-12 02:30 UTC none ever has (19 hours,
   two cron expressions, disabled and re-enabled at 01:13); manual runs all succeed. Nothing on our side
   is wrong (default branch, active, Actions allowed, commits linked to the account, no GitHub incident):
   GitHub runs schedules best-effort, and a new repository's first schedule can take a day or more.
   Until it starts, start a run by hand after a session (`gh workflow run stats`). If it still has not
   started by 2026-12-14, trigger it from outside (the VPS, once there is one, calling `workflow_dispatch`).
1. Next, from upstream's aims (CLAUDE.md, "What upstream is for"):
   - Later: the programs built on sol-pqtlsn on devnet (escrow, feeds, sentry, lockfile).
   - Later, on a host that stays up: run an independent seat, or a published notary. dregg's horizon map
     queues "an independently deployed, published notary", and pqtlsn's BUILDING lists "a public notary
     to point at" as missing. Needs the VPS, and the maintainer's go-ahead.
2. Size, for later (not a problem yet): if the index grows large, store each address once and point at it
   (the `ix.accounts` JSON is most of the file).
3. Drop our demo workaround once the local demo is re-verified at the new upstream.
4. Left from the two reviews (none of these is on devnet yet unless said):
   - Lifecycles the ledger alone cannot tell (see the open question on state events): a SETTLE after a
     lapsed claim only reopens the request (upstream `settle`, `claim_lapsed`) but is counted as settled;
     a released request's conclusion (fulfilled, unanswered, no answer, faulted) is in the request account
     only; a request address can be used again after `CloseRequest` (requester + nonce), which would merge
     two requests into one row (the CreateRequest nonce, if the wire crate decodes it, could split them).
   - `watch`: two changes of one account in one slot keep only the first decoded state (key
     `(address, slot)`), and it subscribes at `confirmed` without reconciling forks. Not used for the page.
   - Coverage: `backfill` stops paging at the first kept signature, so a hole left before `pending`
     existed would not be found; a run that keeps no coverage boundary cannot tell. A one-off check:
     compare the endpoint's signature count with `tx`.
   - An index from before the `tx` cost columns (payer, fee, compute_units, payer_delta) is not
     migrated; only local copies that old exist.

## Where upstream's explorer is behind us (noted; we wait, we do not send it)

Checked 2026-12-11 against upstream `origin/main` 5add477 (`explorer/explorer.js`, `docs/EXPLORER.md`,
`docs/BUILDING.md`). Rule: when our work is ahead of upstream's explorer, note it here and wait; no message,
issue or PR upstream unless the maintainer says so.

- A seat's silences: its seat page counts a request as silent once it is sealed and not released
  (`explorer.js`, seat history), so a request still inside its release window shows as a silence. The
  program logs `pqtlsn/silent` only at settlement after the window; we count that event.
- A seat's history: its seat page reads the seat's latest 20 transactions per page (the RPC budget); we
  keep the whole history, per seat and per day.
- `docs/BUILDING.md` still lists as missing an index before `CloseRequest` and a measured picture of what a
  prover spends per request against what it is offered, over several provers: the stats page and the
  open `index.db` do both. It also lists "nothing maps a seat's Jorts key to its operator": we map each
  seat account to its owner (from `CreateSeat`), not the Jorts key.

Where upstream is ahead, we follow rather than wait: it opens released responses from the ledger and
checks them (`docs/EXPLORER.md`, "What it checks"), and it has a contradictions page. We do not rebuild those.

Our pin is `9846e74`, the build devnet runs since its redeploy of 2026-12-11. Upstream `main` has moved on
again (e704d04 "attribution" changes account and instruction layouts); bump the pin when devnet is
redeployed or upgraded from it. The workflow stops on its own if the program id changes.

## Open questions

- Will upstream add request state-change events? This decides between event indexing and snapshot diffing.
  Proposed upstream earlier, no answer; we do not ask again (we show help by shipped work). The two reviews
  of 2026-12-11 found that most of what the index cannot tell comes from this one gap: a request's
  conclusion after it is opened (fulfilled, unanswered, no answer, faulted), a SETTLE that only reopens a
  lapsed claim, and where one lifetime of a request address ends. Only `pqtlsn/silent` is logged today.
  Until then, the way to see them is the watcher on a host that stays up (snapshots of request accounts).
- Hosting: devnet now exists, so a small VPS for the watcher becomes useful; not chosen yet.
