# pqtlsn-explorer

Tools built on top of [emberian/pqtlsn](https://github.com/emberian/pqtlsn)'s Solana program (sol-pqtlsn),
the post-quantum TLS notary from the Dragon's Egg (dregg) project.

**An indexer and a history/stats page**: it keeps every transaction that called sol-pqtlsn for good
and answers what a page that reads the chain live cannot: history of closed requests, seat reliability,
fee totals, request volume. It complements upstream's own explorer, it does not compete with it, and has no live
view of its own (removed 2026-12-12; it was never published).

Upstream has its own read-only explorer (`explorer/`, published at emberian.github.io/pqtlsn/sol/explorer/) and a
two-sided escrow (`sol/escrow`). We do not rebuild either.

## The wider dregg project

Read 2026-12-11 from dregg.net (its pages "the idea", "network", "horizon map", "$DREGG") and the READMEs of
the related repositories under github.com/emberian. Re-read them before relying on this.

- **dregg (Dragon's Egg)** is a formally verified, distributed object-capability system: a Lean 4 kernel
  that is the exact function the node runs; every state change ("turn") is gated by a capability and leaves
  a receipt a light client checks without re-running history. Its thesis: "a computer you do not have to
  trust". Layers: robigalia (the project), dregg (the kernel), deos (the desktop).
- **House rules we follow too:** the relation written in Lean is authoritative, fast implementations do not
  redefine the claim; every public claim names its proof, test, running artifact or exact unfinished
  boundary; limits are named beside claims; it is research, not audited, not for anything of value.
- **The horizon map** lists seventeen research lines. pqtlsn is the "Outside facts" line ("turning the
  world into something checkable": show a third party what a server said over TLS). Its queued item there,
  and a "missing" item in pqtlsn's `docs/BUILDING.md`, is an independently deployed, published notary.
- **Around it on Solana (devnet):** sol-pqtlsn (HTTPS facts decrypted on-chain, with its consumer,
  registry sentry, lockfile attestation, escrow and feeds); dreggference (confidential AI inference with
  operator bonds in DREGG); Dragon's Clutch (fully collateralized prediction markets, priced from Pyth
  today); sol-misc (passwap); qsag (post-quantum threshold signatures, with a Solana program).
  dregg-winter-workshop gathers the post-quantum custody, zero-knowledge and confidential-inference repos.
- **$DREGG**, in dregg.net's own three statements: it does nothing in-protocol today; during the devnet it
  will be accepted as payment for services; it is not an investment. We only ever touch the devnet test
  mint, and we never describe DREGG as having value.
- **Where we fit:** a durable, checkable record of what sol-pqtlsn did on-chain (every number links to the
  ledger), and, later, an independent operator (a seat or a published notary on a host that stays up),
  which is what upstream's trust model and horizon map ask for.

## What upstream is for, and how we serve it

Read from upstream's README, `docs/DESIGN.md` and `docs/BUILDING.md` (2026-12-11). Re-read them when they change.

- **Aim.** A Solana program asks an HTTPS API a question; a prover answers it in a post-quantum TLS session
  with one seat; the program decrypts the response and extracts the value itself. Research code, not
  audited, not on mainnet; claims are stated narrowly and measured, and where docs and code disagree the
  code is right.
- **Trust is per seat.** "One seat is one trust root"; "a pool answer is as good as its seat". A reader
  that needs more combines sessions on seats it believes have **different operators**. So what a
  consumer needs to know is how each seat behaved, and which seats one operator runs.
- **What upstream lists for builders to add** (`docs/BUILDING.md`, "The four ideas"): an index before
  `CloseRequest`; a map from a seat's key to its operator; a measured picture of what a prover spends per
  request against what it is offered, over several provers.
- **Our part:** the durable record behind those questions, done the way upstream works: decode only
  through the wire crate, generated not hand-copied, every number checkable on the ledger, narrow claims
  with dates. We do not rebuild what upstream has (response checking, the contradictions page, the escrow).

## Hard rules

- **This repository is public and holds our own work.** Notes about other projects, and changes prepared for them, are
  not kept here: no such note in a document, a comment or a commit message. What is written here is written for every
  reader, upstream's author included: respectful, short, and with its evidence. A difference from upstream is stated as a
  fact about our own method.
- **Language.** Everything committed, pushed or posted publicly is in English: code, comments, docs, commit
  messages, issues, PRs. Conversation with the maintainer may be in another language. That is fine, but it
  never goes into the repo.
- **No personal data or secrets, ever.** No real names, emails, home paths, addresses, phone numbers,
  government IDs, API keys, tokens, RPC URLs with keys, wallet seeds or Solana keypairs. Keys live in `.env`
  (gitignored) and are read from the environment.
  - `.githooks/` blocks commits that match these patterns, and scans the commit message too. `privacy.py` adds IP
    addresses (but loopback, any and the documentation ranges), Windows user paths and coordinates; `security-check.py`
    looks for the same on the published site. Its hostile-input tests: `.githooks/test-privacy.py`.
  - An image goes in only without metadata (EXIF, XMP, GPS can hold a place): `.githooks/privacy.py --strip FILE`; the
    pre-commit hook refuses one that has it.
  - Never bypass the hooks with `--no-verify`.
  - On a fresh clone, run `git config core.hooksPath .githooks`. A local, never-committed
    `.git/private-words` file lists extra words to block, one per line.
- **Upstream is read-only.** `reference/pqtlsn` is a gitignored checkout of the upstream repo, used for reading
  only. Changes to upstream go through a fork and a PR, and only when the maintainer asks.
- **Never hand-copy layouts.** Decode accounts only through the `pqtlsn-sol-wire` crate. Layouts change
  often.
  - `docs/LAYOUTS.md` upstream is authoritative.
  - Every account starts with an 8-byte magic. Check all 8 bytes.

## Upstream facts (verify before relying on them)

- Deployed on **devnet** since 2026-12-10 (`sol/DEVNET.md`). Devnet program ids are not stable: they are
  redeployed or closed whenever the code moves. Read the current id from `sol/DEVNET.md`. Not on mainnet.
- Account layouts move fast. Since `9846e74` the wire crate (now `sol/wire` in upstream's `sol` workspace)
  reads only the current layouts (`request::is_request`, `PQSLREQF` at `1b44a7f`); retired ones were dropped upstream.
  Pin the commit devnet is built from (`sol/DEVNET.md`), not `main`. A redeploy gets new ids: follow
  `docs/REDEPLOY.md`. We read the program that runs and archive no earlier one.
- Events: `pqtlsn/seat`, `pqtlsn/unreleased` (until `1b44a7f` it was `pqtlsn/silent`) and `pqtlsn/request`, below.
- Closed request accounts vanish, and `CloseRequest` becomes permissionless after a grace period. The indexer
  must therefore snapshot every account change and must not rely on reading history later.
- Fees and bonds are paid in the DREGG token (Token-2022). SOL pays transaction fees and rent.
- Upstream's explorer reads history from transactions on demand; we keep it. Its docs name what builders could add: an
  index before `CloseRequest`, a map from a seat's key to its operator, and a measured cost model for provers.
- Request events: upstream's `main` since 0e45890 logs `pqtlsn/request` when a request concludes and when it
  settles. The builds devnet got on 2026-12-12 (`16cd32e`, then `1b44a7f`) come after it.

## Planned stack

- **Indexer (Rust):** depends on `pqtlsn-sol-wire`.
  - Subscribes to program account changes: `programSubscribe` locally, Yellowstone gRPC or Helius on a public
    cluster.
  - Snapshots every change and backfills from transactions.
- **Storage:** one SQLite file (`indexer/src/db.rs`), with a small read API on top. Postgres only if a VPS needs it.
- **Frontend:** Vite + TypeScript: one page, drawn from `stats.json`.

## Workflow

- **Starting a session:** read `STATUS.md` first. It says where we stopped and what is next.
  Then run `scripts/security-check.py` and handle what it reports.
- **Security grows with the project.** A change that adds a new part (a folder, a workflow, a kind of dependency,
  a published page, a key, a server, a new source of outside data) brings its protection in the same commit: a
  check in `scripts/security-check.py` for what can be checked from outside, and a test with hostile input for
  what reads outside data. The script reports parts it does not know; add to its lists only what has its checks.
- **Ending a session:**
  1. Update `STATUS.md`.
  2. Commit.
  3. Push.
- **Division of labor between AI tools:**
  - Claude writes the code.
  - Codex (GPT) is used only as an independent reviewer for important decisions and changes, and does not edit
    the same files.
  - Grok is used by the maintainer to follow X (upstream announcements). Its findings are pasted in by hand.
- **Building and running:** keep long-running processes (validator, indexer) as background jobs, and stop them
  when done. The development machines are not always on, so nothing here may assume 24/7 uptime. The page runs on
  GitHub Actions; the seat on a VPS.
