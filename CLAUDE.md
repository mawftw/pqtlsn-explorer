# pqtlsn-explorer

Tools built on top of [emberian/pqtlsn](https://github.com/emberian/pqtlsn)'s Solana program (sol-pqtlsn),
the post-quantum TLS notary from the Dragon's Egg (dregg) project.

1. **Indexer and history/stats service** (current focus): keeps every account change of sol-pqtlsn for good
   and answers what a page that reads the chain live cannot: history of closed requests, seat reliability,
   fee totals, request volume. It complements upstream's own explorer, it does not compete with it.
2. **Our live page** (`web/`): a small view over the same decoder; secondary.

The upstream author endorsed an explorer and an API-value escrow on 2026-12-09. On 2026-12-10 upstream built
both itself: a read-only explorer (`explorer/`, published at emberian.github.io/pqtlsn/sol/explorer/) and a
two-sided escrow (`sol/escrow`). We do not rebuild either.

## What upstream is for, and how we serve it

Read from upstream's README, `docs/DESIGN.md` and `docs/BUILDING.md` (2026-12-11). Re-read them when they change.

- **Aim.** A Solana program asks an HTTPS API a question; a prover answers it in a post-quantum TLS session
  with one seat; the program decrypts the response and extracts the value itself. Research code, not
  audited, not on mainnet; claims are stated narrowly and measured, and where docs and code disagree the
  code is right.
- **Trust is per seat.** "One seat is one trust root"; "a pool answer is as good as its seat". A reader
  that needs more combines sessions on seats it believes have **different operators**. So what a
  consumer needs to know is how each seat behaved, and which seats one operator runs.
- **What upstream lists as missing for builders** (`docs/BUILDING.md`, "The four ideas"): request state
  events; an index before `CloseRequest`; a map from a seat's key to its operator; a measured picture of
  what a prover spends per request against what it is offered, over several provers.
- **Our part:** the durable record behind those questions, done the way upstream works: decode only
  through the wire crate, generated not hand-copied, every number checkable on the ledger, narrow claims
  with dates. We do not rebuild what upstream has (response checking, the contradictions page, the escrow).

## Hard rules

- **Language.** Everything committed, pushed or posted publicly is in English: code, comments, docs, commit
  messages, issues, PRs. Conversation with the maintainer may be in another language. That is fine, but it
  never goes into the repo.
- **No personal data or secrets, ever.** No real names, emails, home paths, addresses, phone numbers,
  government IDs, API keys, tokens, RPC URLs with keys, wallet seeds or Solana keypairs. Keys live in `.env`
  (gitignored) and are read from the environment.
  - `.githooks/` blocks commits that match these patterns, and scans the commit message too.
  - Never bypass the hooks with `--no-verify`.
  - On a fresh clone, run `git config core.hooksPath .githooks`. A local, never-committed
    `.git/private-words` file lists extra words to block, one per line.
- **Upstream is read-only.** `reference/pqtlsn` is a gitignored checkout of the upstream repo, used for reading
  only. Changes to upstream go through a fork and a PR, and only when the maintainer asks.
- **Never hand-copy layouts.** Decode accounts only through the `pqtlsn-sol-wire` crate. Layouts change
  almost daily.
  - `docs/LAYOUTS.md` upstream is authoritative.
  - `docs/BUILDING.md` sometimes lags behind it.
  - Every account starts with an 8-byte magic. Check all 8 bytes.

## Upstream facts (verify before relying on them)

- Deployed on **devnet** since 2026-12-10 (`sol/DEVNET.md`). Devnet program ids are not stable: they are
  redeployed or closed whenever the code moves. Read the current id from `sol/DEVNET.md`. Not on mainnet.
- Account layouts move fast. The wire crate reads the current request layout and the retired ones
  (`request::layout`); use it instead of checking one magic.
- Request state changes are not logged as events. Only seat events (`pqtlsn/seat`, `pqtlsn/silent`) are.
- Closed request accounts vanish, and `CloseRequest` becomes permissionless after a grace period. The indexer
  must therefore snapshot every account change and must not rely on reading history later.
- Fees and bonds are paid in the DREGG token (Token-2022). SOL pays transaction fees and rent.
- Upstream's explorer reads history from transactions on demand within a small RPC budget and keeps nothing.
  Its docs list as missing: request state-change events, an index before `CloseRequest`, a map from a seat's
  key to its operator, and a measured cost model for provers.
- We have proposed upstream that request state transitions be logged as `sol_log_data` events. No answer yet.

## Planned stack

- **Indexer (Rust):** depends on `pqtlsn-sol-wire`.
  - Subscribes to program account changes: `programSubscribe` locally, Yellowstone gRPC or Helius on a public
    cluster.
  - Snapshots every change and backfills from transactions.
- **Storage:** one SQLite file (`indexer/src/db.rs`), with a small read API on top. Postgres only if a VPS needs it.
- **Frontend:** Vite + TypeScript. Live accounts are decoded in the browser with the wire crate built to wasm;
  history comes from the API.

## Workflow

- **Starting a session:** read `STATUS.md` first. It says where we stopped and what is next.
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
  when done. The dev machine is a laptop that is often off, so nothing here may assume 24/7 uptime. Hosting
  comes later, on a VPS.
