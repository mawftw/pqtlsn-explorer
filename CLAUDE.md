# pqtlsn-explorer

Tools built on top of [emberian/pqtlsn](https://github.com/emberian/pqtlsn)'s Solana program (sol-pqtlsn),
the post-quantum TLS notary from the Dragon's Egg (dregg) project.

1. **Explorer** (current focus): shows sol-pqtlsn requests, seats, fees and outcomes, like a small
   Solscan for this one program.
2. **API-value escrow** (next): releases funds when an HTTPS API returns a value, built from `sol/consumer`.

The upstream author has endorsed both ideas: the explorer "helps most", and the escrow is "the use case it's
actually best at".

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

- Nothing is deployed to a public cluster yet. Everything runs on a local `solana-test-validator`.
- Request state changes are not logged as events. Only seat events (`pqtlsn/seat`, `pqtlsn/silent`) are.
- Closed request accounts vanish, and `CloseRequest` becomes permissionless after a grace period. The indexer
  must therefore snapshot every account change and must not rely on reading history later.
- Fees and bonds are paid in the DREGG token (Token-2022). SOL pays transaction fees and rent.
- The upstream builder's guide's suggested first step for an explorer is a read-only page over a local
  validator running `pqtlsn-sol demo` in a loop, decoding with `pqtlsn-sol-wire` compiled to wasm.
- We have proposed upstream that request state transitions be logged as `sol_log_data` events, and are
  awaiting an answer.

## Planned stack

- **Indexer (Rust):** depends on `pqtlsn-sol-wire`.
  - Subscribes to program account changes: `programSubscribe` locally, Yellowstone gRPC or Helius on a public
    cluster.
  - Snapshots every change and backfills from transactions.
- **Storage:** Postgres, with a small read API on top.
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
