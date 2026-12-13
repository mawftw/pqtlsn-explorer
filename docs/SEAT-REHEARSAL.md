# A seat on a local validator: what it used (2026-12-13)

`PLAN.md` phase 5, step 1: one seat of ours, measured alone, before any seat runs on devnet.

**Set-up.** Upstream `4b7a520` (what devnet's `FHrPFENU…` is built from), Agave 4.0.2's `solana-test-validator`
(legacy transactions), `pqtlsn-sol local up --no-seat`, then `seat create --server api.frankfurter.dev --listen
127.0.0.1:47910` with stock floors. Requests: `pqtlsn-sol ask` for `https://api.frankfurter.dev/v1/latest?base=EUR&symbols=USD`,
`/rates/USD`. One machine, 16 threads, under WSL 2. **The seat and the prover ran on the same machine**, so the link between
them cost no time; a real network is not measured here.

## Per session, the seat alone

From the seat's own log (`phase` lines) and `/usr/bin/time -v`.

| Session | Seat sent | Seat received | Seat's work | Booked | `ask`'s session |
|---|---|---|---|---|---|
| authenticated (2 runs) | 80.1 MB | 50.4 MB | 3.0 to 3.1 s | 1,054 MiB | 31.1 to 31.2 s |
| authenticated, `--check tags` | 86.9 MB | 54.8 MB | 3.7 s | 1,391 MiB | 31.6 s |
| `--engine asymmetric` | 3.1 MB | 25.7 MB | 1.0 s | 589 MiB | 29.0 s |

- Peak resident memory of the seat process over these four sessions, one at a time: 1,196,352 kB. A restarted seat
  that served no session: 13,644 kB.
- The memory each session was booked matches `docs/RUNNING_A_SEAT.md` (1,049, 1,400 and 584 MiB there).
- The seat's own work is 1 to 4 s of each session; the rest is waiting for the chain. A whole `ask` took 43 to 46 s.
- The seat's `release+open` used about 179,000 compute units of about 198,000 asked; its `settle`, 18,164, at a fee of 5,000
  lamports. The release's fee was not read.

## Behaviour checked

- Four requests answered, FULFILLED and settled.
- A seat stopped right after its endorsement and started again: it found the release it owed in its journal
  (`recovery`, owed 1), posted it, then opened and settled the request itself: FULFILLED. Seen twice. The prover's `ask`
  ended with "a peer aborted" and wrote no receipt; its message named `pqtlsn-sol request open` for the answer.
- A seat fee below the floor (1 DREGG): refused at the hello, in 49 ms.
- A second `seat run` on the same keys: refused ("the release key's journal is held by another process").
- Seeds and journals were 0600, their directories 0700.
- The seat listened on 127.0.0.1 only. The test validator's RPC, websocket and faucet ports and UDP 8000 were on
  0.0.0.0: Agave 4.0.2's `solana-test-validator` has no option to bind them elsewhere. Under WSL 2's NAT they were not
  reachable from outside the machine.
- Everything was stopped at the end and the throwaway keys deleted.

## Not measured

Two machines over a real network, several sessions at once, prepared sessions, v1 transactions (Agave 4.5), and devnet.
